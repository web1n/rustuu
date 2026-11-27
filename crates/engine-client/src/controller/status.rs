use std::sync::atomic::Ordering;

use crate::api::{EngineStatus, EngineUpdate};
use crate::controller::EngineController;
use crate::{EngineEvent, EngineSnapshot};

impl EngineController {
    pub(super) fn apply_status(&self, status: EngineStatus) {
        let EngineStatus {
            snapshot: next,
            reconnecting,
        } = status;
        let previous = self.snapshot.borrow().clone();
        let reconnecting_changed =
            self.reconnecting.swap(reconnecting, Ordering::AcqRel) != reconnecting;
        let changed = previous != next;
        self.snapshot.send_replace(next);
        if changed || reconnecting_changed {
            let _ = self.events.send(EngineEvent::StatusChanged);
        }
    }

    pub(super) fn apply_update(&self, update: EngineUpdate) {
        let EngineUpdate { event, status } = update;
        self.reconnecting
            .store(status.reconnecting, Ordering::Release);
        self.snapshot.send_replace(status.snapshot);
        let _ = self.events.send(event);
    }

    pub(super) fn set_disconnected(&self) {
        let previous = self.snapshot.borrow().clone();
        let reconnecting = self.reconnecting.swap(false, Ordering::AcqRel);
        let disconnected = EngineSnapshot::default();
        let changed = previous != disconnected;
        self.snapshot.send_replace(disconnected);
        if reconnecting || changed {
            let _ = self.events.send(EngineEvent::Disconnected);
        }
    }
}
