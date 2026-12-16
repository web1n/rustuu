use std::path::Path;

use remoc::rtc::ServerShared;
use remoc::{rch, Cfg, Connect, ConnectExt};
use rustuu_accelerator_core::{AcceleratorCore, AcceleratorEvent};
use std::sync::Arc;
use tokio::net::UnixStream;
use tokio::sync::{broadcast, Mutex};
use tokio::task::JoinHandle;

use crate::snapshot::{engine_status, engine_update};
use crate::system_proxy::SystemProxyManager;
use rustuu_common::AccelerationPhase;
use rustuu_engine_ipc::api::{EngineApi, EngineApiServerShared};
use rustuu_engine_ipc::{EngineError, EngineOptions, EngineStatus, EngineUpdate};
use rustuu_logging::{global_log_store, LogRecord, LogStore, LOG_CAPACITY};
use uu_control::ControlConfig;

struct EngineService {
    accelerator: Mutex<Option<Arc<AcceleratorCore>>>,
    updates: rch::broadcast::Sender<EngineUpdate>,
    logs: Arc<LogStore>,
    log_updates: rch::broadcast::Sender<LogRecord>,
    log_forwarder: Mutex<Option<JoinHandle<()>>>,
    event_forwarder: Mutex<Option<JoinHandle<()>>>,
    system_proxy: Mutex<Option<Arc<SystemProxyManager>>>,
}

impl EngineService {
    fn new() -> Self {
        let logs = global_log_store();
        let mut log_receiver = logs.subscribe();
        let log_updates = rch::broadcast::Sender::default();
        let forwarded_logs = log_updates.clone();
        let log_forwarder = tokio::spawn(async move {
            loop {
                match log_receiver.recv().await {
                    Ok(record) => {
                        let receiver_count = forwarded_logs.receiver_count();
                        let target = record.target.clone();
                        let message = record.message.clone();
                        if let Err(error) = forwarded_logs.send(record) {
                            // Avoid sending this diagnostic through the same log channel,
                            // which would recursively trigger another failed send.
                            if receiver_count > 0 {
                                eprintln!(
                                    "Engine log IPC broadcast failed target={target:?} message={message:?}: {error}"
                                );
                            }
                        }
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {
                        continue;
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                }
            }
        });
        Self {
            accelerator: Mutex::new(None),
            updates: Default::default(),
            logs,
            log_updates,
            log_forwarder: Mutex::new(Some(log_forwarder)),
            event_forwarder: Mutex::new(None),
            system_proxy: Mutex::new(None),
        }
    }
}

impl EngineService {
    async fn accelerator(&self) -> Result<Arc<AcceleratorCore>, EngineError> {
        self.accelerator
            .lock()
            .await
            .clone()
            .ok_or_else(|| EngineError::Message("engine has not been initialized".into()))
    }

    async fn stop(&self) {
        if let Some(accelerator) = self.accelerator.lock().await.take() {
            accelerator.stop().await;
        }
        if let Some(system_proxy) = self.system_proxy.lock().await.take() {
            if let Err(error) = system_proxy.disable().await {
                tracing::warn!(%error, "Failed to disable system proxy during engine shutdown");
            }
        }
        if let Some(event_forwarder) = self.event_forwarder.lock().await.take() {
            event_forwarder.abort();
        }
        if let Some(log_forwarder) = self.log_forwarder.lock().await.take() {
            log_forwarder.abort();
        }
    }
}

impl EngineApi for EngineService {
    async fn subscribe(&self) -> Result<rch::broadcast::Receiver<EngineUpdate>, EngineError> {
        Ok(self.updates.subscribe(32))
    }

    async fn subscribe_logs(
        &self,
    ) -> Result<(Vec<LogRecord>, rch::broadcast::Receiver<LogRecord>), EngineError> {
        // Subscribe before taking the snapshot so records written during the
        // snapshot are present in at least one side of the handoff.
        let receiver = self.log_updates.subscribe(LOG_CAPACITY + 32);
        let snapshot = self.logs.snapshot(LOG_CAPACITY);
        Ok((snapshot, receiver))
    }

    async fn initialize(
        &self,
        config: Option<ControlConfig>,
        options: EngineOptions,
        mixed_proxy_port: u16,
    ) -> Result<EngineStatus, EngineError> {
        let mut current = self.accelerator.lock().await;
        if current.is_some() {
            return Err(EngineError::Message("engine is already initialized".into()));
        }
        let updates = self.updates.clone();
        let system_proxy = SystemProxyManager::new(options.auto_system_proxy);
        *self.system_proxy.lock().await = Some(system_proxy.clone());
        tracing::info!(configured = config.is_some(), "Initializing engine core");
        let accelerator = AcceleratorCore::new_with_proxy_port(config, mixed_proxy_port);
        let events = accelerator.subscribe();
        accelerator.start();
        *current = Some(accelerator.clone());
        drop(current);

        let event_forwarder = tokio::spawn(forward_events(
            accelerator.clone(),
            events,
            updates,
            system_proxy,
            options.auto_tun,
        ));
        *self.event_forwarder.lock().await = Some(event_forwarder);
        tracing::info!("Engine core initialized");
        Ok(engine_status(&accelerator).await)
    }

    async fn snapshot(&self) -> Result<EngineStatus, EngineError> {
        let accelerator = self.accelerator().await?;
        Ok(engine_status(&accelerator).await)
    }

    async fn request_bound_check(&self) -> Result<(), EngineError> {
        self.accelerator()
            .await?
            .request_bound_check()
            .await
            .map_err(EngineError::Message)
    }

    async fn reconnect(&self) -> Result<(), EngineError> {
        let accelerator = self.accelerator().await?;
        accelerator
            .reconnect()
            .await
            .map_err(EngineError::Message)?;
        Ok(())
    }
}

async fn forward_events(
    accelerator: Arc<AcceleratorCore>,
    mut events: broadcast::Receiver<AcceleratorEvent>,
    updates: rch::broadcast::Sender<EngineUpdate>,
    system_proxy: Arc<SystemProxyManager>,
    auto_tun: bool,
) {
    let mut last_proxy_error = None;
    let mut auto_tun_attempted = false;
    loop {
        let Some(event) = receive_accelerator_event(&mut events).await else {
            break;
        };
        if matches!(
            &event,
            AcceleratorEvent::Reconnecting | AcceleratorEvent::Disconnected
        ) {
            auto_tun_attempted = false;
        }
        if !maybe_start_automatic_tun(
            &accelerator,
            &updates,
            &event,
            auto_tun,
            &mut auto_tun_attempted,
        )
        .await
        {
            break;
        }
        if !sync_system_proxy_for_event(
            &accelerator,
            &system_proxy,
            &updates,
            &event,
            &mut last_proxy_error,
        )
        .await
        {
            break;
        }
        if !publish_engine_event(&accelerator, &updates, event).await {
            tracing::debug!("Engine event receiver disconnected");
            break;
        }
    }
}

async fn receive_accelerator_event(
    events: &mut broadcast::Receiver<AcceleratorEvent>,
) -> Option<AcceleratorEvent> {
    match events.recv().await {
        Ok(event) => Some(event),
        Err(broadcast::error::RecvError::Lagged(skipped)) => {
            tracing::warn!(
                skipped,
                "Accelerator event queue lagged; syncing current state"
            );
            Some(AcceleratorEvent::StatusChanged)
        }
        Err(broadcast::error::RecvError::Closed) => None,
    }
}

async fn maybe_start_automatic_tun(
    accelerator: &Arc<AcceleratorCore>,
    updates: &rch::broadcast::Sender<EngineUpdate>,
    event: &AcceleratorEvent,
    auto_tun: bool,
    attempted: &mut bool,
) -> bool {
    if !rustuu_accelerator_core::TUN_SUPPORTED
        || !auto_tun
        || !matches!(event, AcceleratorEvent::StatusChanged)
    {
        return true;
    }

    let snapshot = accelerator.snapshot().await;
    if accelerator.is_reconnecting() {
        return true;
    }
    if !snapshot.connected || snapshot.phase != AccelerationPhase::Active {
        *attempted = false;
        let _ = accelerator.stop_tun().await;
        return true;
    }
    if *attempted {
        return true;
    }
    *attempted = true;

    let Err(error) = accelerator.start_tun().await else {
        return true;
    };
    let published =
        publish_engine_event(accelerator, updates, AcceleratorEvent::TunFailed(error)).await;
    published
}

async fn sync_system_proxy_for_event(
    accelerator: &Arc<AcceleratorCore>,
    system_proxy: &Arc<SystemProxyManager>,
    updates: &rch::broadcast::Sender<EngineUpdate>,
    event: &AcceleratorEvent,
    last_proxy_error: &mut Option<String>,
) -> bool {
    let result = match event {
        AcceleratorEvent::StatusChanged => {
            let snapshot = accelerator.snapshot().await;
            let proxy = accelerator.proxy_info().await;
            system_proxy.sync_automatic(snapshot, proxy).await
        }
        AcceleratorEvent::Reconnecting
        | AcceleratorEvent::Disconnected
        | AcceleratorEvent::Failed(_) => system_proxy.disable().await,
        AcceleratorEvent::TunFailed(_) | AcceleratorEvent::ProxyFailed(_) => Ok(false),
    };

    match result {
        Err(error) if last_proxy_error.as_deref() != Some(error.as_str()) => {
            *last_proxy_error = Some(error.clone());
            publish_engine_event(accelerator, updates, AcceleratorEvent::ProxyFailed(error)).await
        }
        Err(_) => true,
        Ok(_) => {
            *last_proxy_error = None;
            true
        }
    }
}

async fn publish_engine_event(
    accelerator: &Arc<AcceleratorCore>,
    updates: &rch::broadcast::Sender<EngineUpdate>,
    event: AcceleratorEvent,
) -> bool {
    match &event {
        AcceleratorEvent::TunFailed(message) => {
            tracing::warn!(error = %message, "TUN setup failed")
        }
        AcceleratorEvent::ProxyFailed(message) => {
            tracing::warn!(error = %message, "System proxy setup failed")
        }
        _ => {}
    }
    updates
        .send(engine_update(accelerator, event).await)
        .is_ok()
}

pub(crate) async fn serve(socket_path: &Path) -> Result<(), String> {
    tracing::info!("Engine IPC server started");
    let service = Arc::new(EngineService::new());
    let (server, client) = EngineApiServerShared::<_, remoc::codec::Default>::new(service.clone());
    let stream = UnixStream::connect(socket_path)
        .await
        .map_err(|error| format!("failed to connect to engine IPC socket: {error}"))?;
    let (reader, writer) = stream.into_split();
    let connection = Connect::io(Cfg::default(), reader, writer);
    connection
        .provide(client)
        .await
        .map_err(|error| format!("failed to establish Remoc connection: {error}"))?;

    let result = server
        .serve()
        .await
        .map_err(|error| format!("Remoc service stopped: {error}"));
    service.stop().await;
    tracing::info!("Engine IPC server stopped");
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustuu_engine_ipc::api::EngineApiClient;
    use rustuu_engine_ipc::{EngineEvent, EngineSnapshot};
    use tokio::time::{timeout, Duration};

    #[tokio::test]
    async fn remoc_loopback_returns_service_errors_and_closes_after_peer_disconnect() {
        let (server_stream, client_stream) = tokio::io::duplex(64 * 1024);
        let (server_reader, server_writer) = tokio::io::split(server_stream);
        let (client_reader, client_writer) = tokio::io::split(client_stream);
        let service = Arc::new(EngineService::new());
        let (server, client) =
            EngineApiServerShared::<_, remoc::codec::Default>::new(service.clone());
        let server_service = service.clone();
        let server_task = tokio::spawn(async move {
            Connect::io(Cfg::default(), server_reader, server_writer)
                .provide(client)
                .await
                .unwrap();
            let result = server.serve().await;
            server_service.stop().await;
            result
        });

        let api: EngineApiClient = Connect::io(Cfg::default(), client_reader, client_writer)
            .consume()
            .await
            .unwrap();

        let snapshot = api.snapshot().await.unwrap_err();
        assert!(matches!(
            snapshot,
            EngineError::Message(message) if message == "engine has not been initialized"
        ));
        let bound_check = api.request_bound_check().await.unwrap_err();
        assert!(matches!(
            bound_check,
            EngineError::Message(message) if message == "engine has not been initialized"
        ));
        let reconnect = api.reconnect().await.unwrap_err();
        assert!(matches!(
            reconnect,
            EngineError::Message(message) if message == "engine has not been initialized"
        ));

        let mut updates = api.subscribe().await.unwrap();
        service
            .updates
            .send(EngineUpdate {
                event: EngineEvent::TunFailed("TUN setup failed".into()),
                status: EngineStatus {
                    snapshot: EngineSnapshot {
                        connected: true,
                        bound: Some(true),
                        connected_nodes: 2,
                        phase: rustuu_common::AccelerationPhase::Active,
                        game: Some("game".into()),
                        zone: Some("zone".into()),
                    },
                    reconnecting: true,
                },
            })
            .unwrap();
        let update = timeout(Duration::from_secs(1), updates.recv())
            .await
            .expect("IPC event should arrive")
            .expect("IPC event stream should remain connected");
        assert!(matches!(
            update.event,
            EngineEvent::TunFailed(message) if message == "TUN setup failed"
        ));
        assert!(update.status.reconnecting);
        assert_eq!(update.status.snapshot.connected_nodes, 2);
        assert_eq!(
            update.status.snapshot.phase,
            rustuu_common::AccelerationPhase::Active
        );

        drop(api);
        let _server_result = timeout(Duration::from_secs(1), server_task)
            .await
            .expect("server should finish after its IPC peer disconnects")
            .expect("server task should join cleanly");
    }
}
