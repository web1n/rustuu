use async_trait::async_trait;
use std::net::Ipv4Addr;
use uu_proto::udp_over_tcp::{UdpChannelBody, UdpOverTcpFrame};
use uu_proxy::{Endpoint, ProxyError, UdpSession};

use super::{registered_notification, LiveUdpSession};

#[async_trait]
impl UdpSession for LiveUdpSession {
    async fn send_to(
        &self,
        payload: &[u8],
        source_port: u16,
        target: &Endpoint,
    ) -> Result<(), ProxyError> {
        if self.manager.is_cancelled() {
            return Err(ProxyError::Unsupported(
                "UU UDP runtime was closed".to_string(),
            ));
        }
        let target_ipv4 = target
            .host
            .parse::<Ipv4Addr>()
            .map_err(|_| {
                ProxyError::Unsupported(
                    "UDP runtime requires a DNS service resolved IPv4 target".to_string(),
                )
            })?
            .octets();
        if self.manager.is_cancelled() {
            return Err(ProxyError::Unsupported(
                "UU UDP runtime was closed".to_string(),
            ));
        }
        let channel = self.channel(source_port).await?;
        let body = UdpChannelBody {
            session_marker: u32::try_from(self.config.session_id).map_err(|_| {
                ProxyError::Unsupported(
                    "UU UDP session id does not fit the bridge protocol".to_string(),
                )
            })?,
            target_ipv4,
            target_port: target.port,
            channel_id: None,
            extension: None,
            payload: payload.to_vec().into(),
        }
        .encode(true)
        .map_err(|error| ProxyError::Unsupported(error.to_string()))?;
        let frame = UdpOverTcpFrame::new(channel.cid.get(), body);
        let payload_len = payload.len();
        let manager_cancel = self.manager.subscribe_cancel();
        let session_cancel = self.manager.subscribe_session_cancel();
        tokio::select! {
            result = channel.tx.send(frame) => {
                result.map_err(|_| ProxyError::Unsupported("UU UDP bridge closed".to_string()))?;
                tracing::debug!(cid = channel.cid.get(), target = %target.host, port = target.port, payload_len, "Sent UDP-over-TCP frame");
                Ok(())
            },
            _ = manager_cancel.cancelled() => Err(ProxyError::Unsupported("UU UDP runtime was closed".to_string())),
            _ = session_cancel.cancelled() => Err(ProxyError::Unsupported("UU control session was closed".to_string())),
        }
    }

    async fn recv_from(&self, payload: &mut [u8]) -> Result<(usize, Endpoint), ProxyError> {
        let channel = loop {
            let notified = registered_notification(&self.channel_ready);
            if let Some(channel) = self.channel.lock().await.as_ref().cloned() {
                break channel;
            }
            let manager_cancel = self.manager.subscribe_cancel();
            let session_cancel = self.manager.subscribe_session_cancel();
            tokio::select! {
                _ = notified => {}
                _ = manager_cancel.cancelled() => {
                    return Err(ProxyError::Unsupported("UU UDP runtime was closed".to_string()));
                }
                _ = session_cancel.cancelled() => {
                    return Err(ProxyError::Unsupported("UU control session was closed".to_string()));
                }
            }
        };
        let mut inbound = channel.rx.lock().await;
        let manager_cancel = self.manager.subscribe_cancel();
        let session_cancel = self.manager.subscribe_session_cancel();
        let received = tokio::select! {
            result = inbound.recv() => result,
            _ = manager_cancel.cancelled() => {
                return Err(ProxyError::Unsupported("UU UDP runtime was closed".to_string()));
            }
            _ = session_cancel.cancelled() => {
                return Err(ProxyError::Unsupported("UU control session was closed".to_string()));
            }
        };
        let Some((data, source)) = received else {
            return Err(ProxyError::Unsupported("UU UDP bridge closed".to_string()));
        };
        if data.len() > payload.len() {
            return Err(ProxyError::Io(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "UU UDP response exceeds SOCKS5 receive buffer",
            )));
        }
        payload[..data.len()].copy_from_slice(&data);
        Ok((data.len(), source))
    }
}
