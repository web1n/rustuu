mod udp;

use std::future::Future;
use std::sync::Arc;

use tokio::sync::{mpsc, Mutex, Notify};
use uu_channel::ChannelError;
use uu_proto::udp_over_tcp::UdpOverTcpFrame;
use uu_proxy::{Endpoint, ProxyError};

use super::bridge::{run_bridge, BridgeContext};
use super::{UdpCid, UdpRuntimeManager};

pub(super) fn registered_notification(notify: &Notify) -> impl Future<Output = ()> + '_ {
    let mut notified = Box::pin(notify.notified());
    notified.as_mut().enable();
    notified
}

struct UdpChannel {
    cid: UdpCid,
    tx: mpsc::Sender<UdpOverTcpFrame>,
    rx: Mutex<mpsc::Receiver<(Vec<u8>, Endpoint)>>,
}

/// One SOCKS5 UDP association backed by one standard UU TCP bridge.
///
/// A bridge is deliberately kept private to an association here. The router
/// can multiplex channels, but keeping the first implementation one-to-one
/// makes response ownership and teardown explicit while the protocol is being
/// validated against the device.
pub(crate) struct LiveUdpSession {
    manager: Arc<UdpRuntimeManager>,
    config: uu_channel::RawConfig,
    channel: Mutex<Option<Arc<UdpChannel>>>,
    channel_ready: Notify,
}

impl LiveUdpSession {
    pub(crate) fn new(manager: Arc<UdpRuntimeManager>, config: uu_channel::RawConfig) -> Self {
        Self {
            manager,
            config,
            channel: Mutex::new(None),
            channel_ready: Notify::new(),
        }
    }

    async fn channel(&self, source_port: u16) -> Result<Arc<UdpChannel>, ProxyError> {
        let mut slot = self.channel.lock().await;
        if let Some(channel) = slot.as_ref() {
            return Ok(channel.clone());
        }
        let session_marker = u32::try_from(self.config.session_id).map_err(|_| {
            ProxyError::Unsupported(
                "UU UDP session id does not fit the bridge protocol".to_string(),
            )
        })?;
        if self.manager.is_cancelled() {
            return Err(ProxyError::Unsupported(
                "UU UDP runtime is no longer active".to_string(),
            ));
        }
        let cid = self
            .manager
            .allocate_cid(source_port)
            .await
            .ok_or_else(|| ProxyError::Unsupported("no UDP channel id is available".to_string()))?;
        let (bridge_id, bridge) = match self
            .manager
            .connect_standard_bridge(
                &self.config.data_host,
                self.config.data_port,
                self.config.session_id,
                self.config.connect_timeout,
            )
            .await
        {
            Ok(value) => value,
            Err(error) => {
                self.manager.unregister_channel(cid).await;
                return Err(channel_error(error));
            }
        };
        if let Err(error) = self.manager.bind_channel(cid, bridge_id).await {
            self.manager.unregister_channel(cid).await;
            self.manager.remove_bridge(bridge_id).await;
            return Err(ProxyError::Unsupported(error.to_string()));
        }

        let (reader, writer) = bridge.into_split();
        let (tx, outbound) = mpsc::channel::<UdpOverTcpFrame>(32);
        let (inbound, rx) = mpsc::channel::<(Vec<u8>, Endpoint)>(32);
        let channel = Arc::new(UdpChannel {
            cid,
            tx,
            rx: Mutex::new(rx),
        });
        let manager = self.manager.clone();
        let manager_cancel = manager.subscribe_cancel();
        let session_cancel = manager.subscribe_session_cancel();
        let task = tokio::spawn(async move {
            run_bridge(BridgeContext {
                reader,
                writer,
                outbound,
                inbound,
                cid,
                bridge_id,
                session_marker,
                manager,
                manager_cancel,
                session_cancel,
            })
            .await;
        });
        if !self.manager.register_bridge_task(bridge_id, task).await {
            self.manager.unregister_channel(cid).await;
            return Err(ProxyError::Unsupported(
                "UU UDP runtime was closed while starting the bridge".to_string(),
            ));
        }
        tracing::debug!(
            host = %self.config.data_host,
            port = self.config.data_port,
            session_id_present = self.config.session_id != 0,
            cid = cid.get(),
            bridge_id = bridge_id.get(),
            "Standard UDP bridge connected"
        );
        *slot = Some(channel.clone());
        self.channel_ready.notify_waiters();
        Ok(channel)
    }
}

fn channel_error(error: ChannelError) -> ProxyError {
    ProxyError::Upstream(Box::new(error))
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use tokio::sync::Notify;
    use tokio::time::timeout;

    use super::registered_notification;

    #[tokio::test]
    async fn notification_is_registered_before_its_future_is_polled() {
        let notify = Notify::new();
        let notified = registered_notification(&notify);
        notify.notify_waiters();

        timeout(Duration::from_secs(1), notified)
            .await
            .expect("registered notification should not be lost");
    }
}
