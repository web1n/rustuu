use std::path::Path;

use remoc::rtc::ServerShared;
use remoc::{rch, Cfg, Connect, ConnectExt};
use rustuu_accelerator_core::{AcceleratorCore, AcceleratorEvent};
use std::sync::Arc;
use tokio::net::UnixStream;
use tokio::sync::{broadcast, Mutex};
use tokio::task::JoinHandle;

use crate::snapshot::{engine_status, engine_update};
use rustuu_engine_ipc::api::{EngineApi, EngineApiServerShared};
use rustuu_engine_ipc::{EngineError, EngineOptions, EngineStatus, EngineUpdate};
use uu_control::ControlConfig;

struct EngineService {
    accelerator: Mutex<Option<Arc<AcceleratorCore>>>,
    updates: rch::broadcast::Sender<EngineUpdate>,
    event_forwarder: Mutex<Option<JoinHandle<()>>>,
}

impl EngineService {
    fn new() -> Self {
        Self {
            accelerator: Mutex::new(None),
            updates: Default::default(),
            event_forwarder: Mutex::new(None),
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
        if let Some(event_forwarder) = self.event_forwarder.lock().await.take() {
            event_forwarder.abort();
        }
    }
}

impl EngineApi for EngineService {
    async fn subscribe(&self) -> Result<rch::broadcast::Receiver<EngineUpdate>, EngineError> {
        Ok(self.updates.subscribe(32))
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
) {
    loop {
        let Some(event) = receive_accelerator_event(&mut events).await else {
            break;
        };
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

async fn publish_engine_event(
    accelerator: &Arc<AcceleratorCore>,
    updates: &rch::broadcast::Sender<EngineUpdate>,
    event: AcceleratorEvent,
) -> bool {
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
