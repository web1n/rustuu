use rustuu_accelerator_core::{AcceleratorCore, AcceleratorEvent, AcceleratorSnapshot};
use rustuu_engine_ipc::{EngineEvent, EngineSnapshot, EngineStatus, EngineUpdate};

fn engine_snapshot(snapshot: AcceleratorSnapshot) -> EngineSnapshot {
    EngineSnapshot {
        connected: snapshot.connected,
        bound: snapshot.bound,
        connected_nodes: snapshot.connected_nodes,
        phase: snapshot.phase,
        game: snapshot.game,
        zone: snapshot.zone,
    }
}

fn engine_event(event: AcceleratorEvent) -> EngineEvent {
    match event {
        AcceleratorEvent::StatusChanged => EngineEvent::StatusChanged,
        AcceleratorEvent::Reconnecting => EngineEvent::Reconnecting,
        AcceleratorEvent::Disconnected => EngineEvent::Disconnected,
        AcceleratorEvent::Failed(message) => EngineEvent::Failed(message),
        AcceleratorEvent::TunFailed(message) => EngineEvent::TunFailed(message),
        AcceleratorEvent::ProxyFailed(message) => EngineEvent::ProxyFailed(message),
    }
}

pub(super) async fn engine_status(core: &AcceleratorCore) -> EngineStatus {
    EngineStatus {
        snapshot: engine_snapshot(core.snapshot().await),
        reconnecting: core.is_reconnecting(),
    }
}

pub(super) async fn engine_update(core: &AcceleratorCore, event: AcceleratorEvent) -> EngineUpdate {
    EngineUpdate {
        event: engine_event(event),
        status: engine_status(core).await,
    }
}
