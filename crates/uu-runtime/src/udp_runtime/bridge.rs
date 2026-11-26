use std::net::Ipv4Addr;
use std::sync::Arc;

use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;
use uu_proto::udp_over_tcp::{UdpChannelBody, UdpOverTcpFrame};
use uu_proxy::Endpoint;

use super::{BridgeId, UdpCid, UdpRuntimeManager};

pub(super) struct BridgeContext {
    pub(super) reader: uu_channel::UdpTcpBridgeReader,
    pub(super) writer: uu_channel::UdpTcpBridgeWriter,
    pub(super) outbound: mpsc::Receiver<UdpOverTcpFrame>,
    pub(super) inbound: mpsc::Sender<(Vec<u8>, Endpoint)>,
    pub(super) cid: UdpCid,
    pub(super) bridge_id: BridgeId,
    pub(super) session_marker: u32,
    pub(super) manager: Arc<UdpRuntimeManager>,
    pub(super) manager_cancel: CancellationToken,
    pub(super) session_cancel: CancellationToken,
}

pub(super) async fn run_bridge(context: BridgeContext) {
    let BridgeContext {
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
    } = context;
    let reader_task = tokio::spawn(read_bridge(
        reader,
        inbound,
        cid,
        bridge_id,
        session_marker,
        manager_cancel.clone(),
        session_cancel.clone(),
    ));
    let writer_task = tokio::spawn(write_bridge(
        writer,
        outbound,
        cid,
        bridge_id,
        manager_cancel,
        session_cancel,
    ));
    tokio::pin!(reader_task);
    tokio::pin!(writer_task);
    tokio::select! {
        _ = &mut reader_task => writer_task.abort(),
        _ = &mut writer_task => reader_task.abort(),
    }
    manager.unregister_channel(cid).await;
    manager.remove_bridge(bridge_id).await;
}

async fn read_bridge(
    mut reader: uu_channel::UdpTcpBridgeReader,
    inbound: mpsc::Sender<(Vec<u8>, Endpoint)>,
    cid: UdpCid,
    bridge_id: BridgeId,
    session_marker: u32,
    manager_cancel: CancellationToken,
    session_cancel: CancellationToken,
) {
    let mut buffer = vec![0u8; 16 * 1024];
    loop {
        let frames = tokio::select! {
            result = reader.recv(&mut buffer) => match result {
                Ok(frames) => frames,
                Err(error) => {
                    tracing::debug!(?error, cid = cid.get(), bridge_id = bridge_id.get(), "UDP bridge read stopped");
                    break;
                }
            },
            _ = inbound.closed() => break,
            _ = manager_cancel.cancelled() => break,
            _ = session_cancel.cancelled() => break,
        };
        for frame in frames {
            if frame.channel_id != cid.get() {
                tracing::debug!(
                    expected = cid.get(),
                    actual = frame.channel_id,
                    bridge_id = bridge_id.get(),
                    "Discarding UDP bridge frame for an unknown channel"
                );
                continue;
            }
            let body = match UdpChannelBody::decode(&frame.body, true, false) {
                Ok(body) => body,
                Err(error) => {
                    tracing::debug!(
                        ?error,
                        cid = cid.get(),
                        "Discarding malformed UDP bridge body"
                    );
                    continue;
                }
            };
            if body.session_marker != session_marker {
                tracing::debug!(
                    expected = session_marker,
                    actual = body.session_marker,
                    cid = cid.get(),
                    "Discarding UDP bridge frame for a different session"
                );
                continue;
            }
            let source = Endpoint {
                host: Ipv4Addr::from(body.target_ipv4).to_string(),
                port: body.target_port,
            };
            tracing::debug!(
                cid = cid.get(),
                source = %source.host,
                port = source.port,
                payload_len = body.payload.len(),
                "Received UDP-over-TCP frame"
            );
            tokio::select! {
                result = inbound.send((body.payload.to_vec(), source)) => {
                    if result.is_err() { return; }
                }
                _ = manager_cancel.cancelled() => return,
                _ = session_cancel.cancelled() => return,
            }
        }
    }
}

async fn write_bridge(
    mut writer: uu_channel::UdpTcpBridgeWriter,
    mut outbound: mpsc::Receiver<UdpOverTcpFrame>,
    cid: UdpCid,
    bridge_id: BridgeId,
    manager_cancel: CancellationToken,
    session_cancel: CancellationToken,
) {
    loop {
        let Some(frame) = (tokio::select! {
            frame = outbound.recv() => frame,
            _ = manager_cancel.cancelled() => return,
            _ = session_cancel.cancelled() => return,
        }) else {
            return;
        };
        tokio::select! {
            result = writer.send(&frame) => {
                if let Err(error) = result {
                    tracing::debug!(?error, cid = cid.get(), bridge_id = bridge_id.get(), "UDP bridge write stopped");
                    return;
                }
            }
            _ = manager_cancel.cancelled() => return,
            _ = session_cancel.cancelled() => return,
        }
    }
}

#[derive(Clone)]
pub(crate) struct UdpRuntimeSlot {
    pub(crate) generation: u64,
    pub(crate) manager: Arc<UdpRuntimeManager>,
}

impl UdpRuntimeSlot {
    pub(crate) fn close(&self) {
        self.manager.close();
    }
}
