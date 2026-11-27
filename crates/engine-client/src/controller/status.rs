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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::EngineStatus;
    use tokio::sync::broadcast::error::TryRecvError;

    #[tokio::test]
    async fn status_updates_publish_only_real_state_changes() {
        let controller = EngineController::new(None);
        let mut events = controller.subscribe();

        controller.apply_status(EngineStatus {
            snapshot: EngineSnapshot::default(),
            reconnecting: false,
        });
        assert!(matches!(events.try_recv(), Err(TryRecvError::Empty)));

        controller.apply_status(EngineStatus {
            snapshot: EngineSnapshot::default(),
            reconnecting: true,
        });
        assert!(matches!(events.try_recv(), Ok(EngineEvent::StatusChanged)));
        assert!(controller.is_reconnecting());

        controller.apply_status(EngineStatus {
            snapshot: EngineSnapshot::default(),
            reconnecting: true,
        });
        assert!(matches!(events.try_recv(), Err(TryRecvError::Empty)));
    }

    #[tokio::test]
    async fn updates_forward_events_and_disconnected_resets_state_once() {
        let controller = EngineController::new(None);
        let mut events = controller.subscribe();
        controller.apply_update(EngineUpdate {
            event: EngineEvent::Failed("offline".into()),
            status: EngineStatus {
                snapshot: EngineSnapshot::default(),
                reconnecting: true,
            },
        });
        assert!(matches!(
            events.try_recv(),
            Ok(EngineEvent::Failed(message)) if message == "offline"
        ));
        assert!(controller.is_reconnecting());

        controller.set_disconnected();
        assert!(matches!(events.try_recv(), Ok(EngineEvent::Disconnected)));
        assert!(!controller.is_reconnecting());
        assert!(matches!(events.try_recv(), Err(TryRecvError::Empty)));

        controller.set_disconnected();
        assert!(matches!(events.try_recv(), Err(TryRecvError::Empty)));
    }
}
