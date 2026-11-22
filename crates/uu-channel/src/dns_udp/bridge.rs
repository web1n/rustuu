use tokio::sync::mpsc::{Receiver, Sender};
use uu_proto::udp_over_tcp::{UdpChannelBody, UdpOverTcpFrame};

use crate::{UdpTcpBridgeReader, UdpTcpBridgeWriter};

use super::InboundPacket;

pub(super) async fn run(
    mut reader: UdpTcpBridgeReader,
    mut writer: UdpTcpBridgeWriter,
    mut outbound: Receiver<UdpOverTcpFrame>,
    inbound: Sender<InboundPacket>,
    channel_id: u16,
    session_marker: u32,
) {
    let mut buffer = vec![0u8; 16 * 1024];
    let read = async {
        loop {
            let frames = match reader.recv(&mut buffer).await {
                Ok(frames) => frames,
                Err(error) => {
                    tracing::debug!(?error, channel_id, "Tunneled DNS bridge read stopped");
                    return;
                }
            };
            for frame in frames {
                if frame.channel_id != channel_id {
                    continue;
                }
                let body = match UdpChannelBody::decode(&frame.body, true, false) {
                    Ok(body) if body.session_marker == session_marker => body,
                    _ => continue,
                };
                let source = std::net::SocketAddr::new(
                    std::net::Ipv4Addr::from(body.target_ipv4).into(),
                    body.target_port,
                );
                if inbound.send((body.payload.to_vec(), source)).await.is_err() {
                    return;
                }
            }
        }
    };
    let write = async {
        while let Some(frame) = outbound.recv().await {
            if let Err(error) = writer.send(&frame).await {
                tracing::debug!(?error, channel_id, "Tunneled DNS bridge write stopped");
                return;
            }
        }
    };
    tokio::select! {
        _ = read => {}
        _ = write => {}
    }
}
