use std::net::IpAddr;

use serde::Serialize;
use tokio::io::AsyncWriteExt;
use tokio::net::TcpStream;
use tokio::time::timeout;
use uu_proto::frame::{encode_length_prefixed, DEFAULT_MAX_FRAME};
use uu_proto::proxy_packet;

use crate::config::RawConfig;
use crate::error::ChannelError;

#[derive(Debug, Serialize)]
struct RawOpenHandshake<'a> {
    session_id: u64,
    dst_ip: &'a str,
    dst_port: u16,
    need_responce: u8,
}

pub(crate) async fn open_raw_transport(
    config: &RawConfig,
    target_ip: IpAddr,
    target_port: u16,
    need_responce: u8,
    phase: &'static str,
) -> Result<TcpStream, ChannelError> {
    let mut stream =
        uu_net::connect_tcp(&config.data_host, config.data_port, config.connect_timeout)
            .await
            .map_err(ChannelError::Connect)?;
    let target_text = target_ip.to_string();
    let handshake = RawOpenHandshake {
        session_id: config.session_id,
        dst_ip: &target_text,
        dst_port: target_port,
        need_responce,
    };
    let payload = serde_json::to_vec(&handshake).map_err(ChannelError::Encode)?;
    let packet = proxy_packet::encode(8, &payload, None);
    let frame = encode_length_prefixed(&packet, DEFAULT_MAX_FRAME)
        .map_err(|_| ChannelError::FrameTooLarge)?;
    timeout(config.connect_timeout, stream.write_all(&frame))
        .await
        .map_err(|_| ChannelError::TcpTimeout("command 8 write"))?
        .map_err(ChannelError::Connect)?;
    tracing::debug!(
        target_ip = %target_ip,
        target_port,
        data_host = %config.data_host,
        data_port = config.data_port,
        session_id_present = config.session_id != 0,
        need_responce,
        request_len = frame.len(),
        phase,
        "Raw data channel open request sent"
    );
    Ok(stream)
}
