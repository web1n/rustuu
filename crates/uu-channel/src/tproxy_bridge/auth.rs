use std::time::Duration;

use tokio::io::AsyncReadExt;
use tokio::net::TcpStream;
use tokio::time::timeout;
use uu_proto::tproxy_frame::{TproxyFrame, TproxyHeaderFrame};

use crate::error::ChannelError;

use super::READ_BUFFER_SIZE;

pub(super) fn encode_tproxy_header(xor_key: u8, frame: &[u8]) -> Result<Vec<u8>, ChannelError> {
    let clear = TproxyHeaderFrame::decode(frame, None).map_err(ChannelError::TproxyHeaderFrame)?;
    clear
        .encode((xor_key != 0).then_some(xor_key))
        .map(|encoded| encoded.to_vec())
        .map_err(ChannelError::TproxyHeaderFrame)
}

pub(super) async fn read_auth_frame(
    stream: &mut TcpStream,
    read_timeout: Duration,
) -> Result<(TproxyFrame, Vec<u8>), ChannelError> {
    let mut buffer = vec![0u8; READ_BUFFER_SIZE];
    let mut wire = Vec::new();
    loop {
        let read = timeout(read_timeout, stream.read(&mut buffer))
            .await
            .map_err(|_| ChannelError::TproxyTimeout("authentication response read"))?
            .map_err(ChannelError::Connect)?;
        if read == 0 {
            return Err(ChannelError::TproxyClosed);
        }
        wire.extend_from_slice(&buffer[..read]);
        if let Some(frame_len) = TproxyFrame::frame_len(&wire).map_err(ChannelError::TproxyFrame)? {
            if wire.len() >= frame_len {
                let remaining = wire.split_off(frame_len);
                let frame = TproxyFrame::decode(&wire).map_err(ChannelError::TproxyFrame)?;
                return Ok((frame, remaining));
            }
        }
    }
}
