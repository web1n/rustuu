use std::sync::atomic::AtomicU8;
use std::sync::Arc;

use tokio::sync::broadcast;
use uu_proxy::Backend;

use crate::events::AcceleratorEvent;

pub const TUN_SUPPORTED: bool = false;

pub(crate) struct TunTunnel;

impl TunTunnel {
    pub(crate) async fn start(
        _backend: Arc<dyn Backend>,
        _events: broadcast::Sender<AcceleratorEvent>,
        _status: Arc<AtomicU8>,
    ) -> Result<Self, String> {
        Err("IPv4 TUN is only implemented on Linux".into())
    }

    pub(crate) async fn stop(&mut self) -> Result<(), String> {
        Err("IPv4 TUN is only implemented on Linux".into())
    }

    pub(crate) fn is_running(&self) -> bool {
        false
    }

    pub(crate) fn cleanup_complete(&self) -> bool {
        true
    }
}
