use uu_runtime::LiveSession;

use crate::lifecycle::AcceleratorCore;
use crate::state::AcceleratorSnapshot;

impl AcceleratorCore {
    pub async fn request_bound_check(&self) -> Result<(), String> {
        let live = self.live.lock().await;
        match live.as_ref() {
            Some(session) => session.request_bound_check(),
            None => Err("control session is not running".to_string()),
        }
    }

    pub async fn snapshot(&self) -> AcceleratorSnapshot {
        let status = {
            let live = self.live.lock().await;
            let Some(session) = live.as_ref() else {
                return AcceleratorSnapshot::default();
            };
            session.status().await
        };
        AcceleratorSnapshot {
            connected: status.connected,
            bound: status.bound,
            connected_nodes: status.connected_nodes,
            phase: status.phase,
            game: status.game,
            zone: status.zone,
        }
    }

    pub async fn proxy_info(&self) -> Option<rustuu_common::ProxyInfo> {
        self.proxy.lock().await.clone()
    }

    pub(crate) async fn wait_for_disconnect(&self) -> bool {
        let Some(mut updates) = self.live.lock().await.as_ref().map(LiveSession::subscribe) else {
            return false;
        };

        loop {
            let connected = self
                .live
                .lock()
                .await
                .as_ref()
                .map(LiveSession::is_connected);
            if connected == Some(false) {
                return true;
            }
            if connected.is_none() {
                return false;
            }
            if updates.changed().await.is_err() {
                return false;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn status_and_bound_checks_handle_missing_live_session() {
        let core = AcceleratorCore::new(None);

        assert_eq!(core.snapshot().await, AcceleratorSnapshot::default());
        assert!(!core.wait_for_disconnect().await);
        assert_eq!(
            core.request_bound_check().await.unwrap_err(),
            "control session is not running"
        );
    }
}
