use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::Duration;

use tokio::sync::Mutex;
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;
use uu_channel::{ChannelError, UdpTcpBridge};

use super::{BridgeId, UdpCid};

#[derive(Default)]
struct RuntimeMaps {
    channels: HashSet<UdpCid>,
    bridges: HashMap<BridgeId, HashSet<UdpCid>>,
    channel_bridges: HashMap<UdpCid, BridgeId>,
    next_bridge_id: u16,
    bridge_tasks: HashMap<BridgeId, JoinHandle<()>>,
}

pub(crate) struct UdpRuntimeManager {
    cancel: CancellationToken,
    session_cancel: CancellationToken,
    maps: Mutex<RuntimeMaps>,
}

impl UdpRuntimeManager {
    pub(crate) fn new(session_cancel: CancellationToken) -> Arc<Self> {
        Arc::new(Self {
            cancel: CancellationToken::new(),
            session_cancel,
            maps: Mutex::new(RuntimeMaps::default()),
        })
    }

    pub(crate) fn subscribe_cancel(&self) -> CancellationToken {
        self.cancel.clone()
    }

    pub(crate) fn subscribe_session_cancel(&self) -> CancellationToken {
        self.session_cancel.clone()
    }

    pub(crate) fn is_cancelled(&self) -> bool {
        self.cancel.is_cancelled() || self.session_cancel.is_cancelled()
    }

    pub(crate) fn close(&self) {
        self.cancel.cancel();
    }

    pub(crate) async fn allocate_cid(&self, source_port: u16) -> Option<UdpCid> {
        if self.is_cancelled() {
            return None;
        }
        let mut maps = self.maps.lock().await;
        let candidate = super::allocate_cid_value(source_port, |value| {
            maps.channels.contains(&UdpCid::new(value))
        })?;
        let cid = UdpCid::new(candidate);
        maps.channels.insert(cid);
        Some(cid)
    }

    pub(crate) async fn allocate_bridge(&self) -> Option<BridgeId> {
        if self.is_cancelled() {
            return None;
        }
        let mut maps = self.maps.lock().await;
        for _ in 0..=u16::MAX {
            let candidate = BridgeId::new(u32::from(maps.next_bridge_id));
            maps.next_bridge_id = maps.next_bridge_id.wrapping_add(1);
            if maps.bridges.contains_key(&candidate) {
                continue;
            }
            maps.bridges.insert(candidate, HashSet::new());
            return Some(candidate);
        }
        None
    }

    pub(crate) async fn connect_standard_bridge(
        &self,
        host: &str,
        port: u16,
        session_id: u64,
        timeout: Duration,
    ) -> Result<(BridgeId, UdpTcpBridge), ChannelError> {
        if self.is_cancelled() {
            return Err(ChannelError::BridgeClosed);
        }
        let bridge_id = self
            .allocate_bridge()
            .await
            .ok_or(ChannelError::BridgeClosed)?;
        match UdpTcpBridge::connect(host, port, session_id, bridge_id.get(), timeout).await {
            Ok(bridge) => Ok((bridge_id, bridge)),
            Err(error) => {
                self.remove_bridge(bridge_id).await;
                Err(error)
            }
        }
    }

    pub(crate) async fn bind_channel(
        &self,
        cid: UdpCid,
        bridge_id: BridgeId,
    ) -> Result<(), &'static str> {
        if self.is_cancelled() {
            return Err("UDP runtime is cancelled");
        }
        let mut maps = self.maps.lock().await;
        if !maps.channels.contains(&cid) {
            return Err("UDP channel is not registered");
        }
        if !maps.bridges.contains_key(&bridge_id) {
            return Err("TCP bridge is not registered");
        }
        if let Some(previous) = maps.channel_bridges.insert(cid, bridge_id) {
            if previous != bridge_id {
                if let Some(previous_channels) = maps.bridges.get_mut(&previous) {
                    previous_channels.remove(&cid);
                }
            }
        }
        let Some(channels) = maps.bridges.get_mut(&bridge_id) else {
            return Err("UDP bridge disappeared");
        };
        channels.insert(cid);
        Ok(())
    }

    pub(crate) async fn unregister_channel(&self, cid: UdpCid) {
        let mut maps = self.maps.lock().await;
        maps.channels.remove(&cid);
        if let Some(bridge_id) = maps.channel_bridges.remove(&cid) {
            if let Some(channels) = maps.bridges.get_mut(&bridge_id) {
                channels.remove(&cid);
            }
        }
    }

    pub(crate) async fn register_bridge_task(
        &self,
        bridge_id: BridgeId,
        task: JoinHandle<()>,
    ) -> bool {
        let mut maps = self.maps.lock().await;
        if !maps.bridges.contains_key(&bridge_id) || self.is_cancelled() {
            task.abort();
            return false;
        }
        maps.bridge_tasks.insert(bridge_id, task);
        true
    }

    pub(super) async fn remove_bridge(&self, bridge_id: BridgeId) {
        let mut maps = self.maps.lock().await;
        if let Some(channels) = maps.bridges.remove(&bridge_id) {
            for cid in channels {
                maps.channels.remove(&cid);
                maps.channel_bridges.remove(&cid);
            }
        }
        maps.bridge_tasks.remove(&bridge_id);
    }

    pub(crate) async fn clear(&self) {
        let mut maps = self.maps.lock().await;
        let tasks = maps
            .bridge_tasks
            .drain()
            .map(|(_, task)| task)
            .collect::<Vec<_>>();
        *maps = RuntimeMaps::default();
        drop(maps);
        for task in tasks {
            task.abort();
        }
    }
}
