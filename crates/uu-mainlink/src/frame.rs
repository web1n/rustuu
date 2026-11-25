use bytes::Bytes;

use uu_crypto::{key::normalize_mainlink_key, rc2_ecb};
use uu_proto::proxy_packet;

use crate::error::MainlinkError;

pub const MAX_FRAME: usize = 0x14000;

#[repr(u32)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MainlinkCommand {
    Login = 0x01,
    ChannelOpen = 0x08,
    ChannelBind = 0x0e,
    Keepalive = 0x11,
}

impl From<MainlinkCommand> for u32 {
    fn from(command: MainlinkCommand) -> Self {
        command as Self
    }
}

pub(crate) fn encode_command(
    endpoint: &str,
    command: u32,
    payload: &[u8],
    field2: Option<u32>,
) -> Result<Bytes, MainlinkError> {
    let key = normalize_mainlink_key(endpoint)
        .map_err(|error| MainlinkError::Crypto(error.to_string()))?;
    let encrypted = rc2_ecb::encrypt(payload, &key);
    let packet = proxy_packet::encode(command, &encrypted, field2);
    uu_proto::frame::encode_length_prefixed(&packet, MAX_FRAME)
        .map_err(|_| MainlinkError::FrameTooLarge(packet.len()))
}

pub(crate) fn decode_response(
    endpoint: &str,
    body: &[u8],
) -> Result<MainlinkResponse, MainlinkError> {
    let packet = proxy_packet::decode_complete(body)?;
    let key = normalize_mainlink_key(endpoint)
        .map_err(|error| MainlinkError::Crypto(error.to_string()))?;
    let payload = rc2_ecb::decrypt(&packet.encrypted, &key)
        .map_err(|error| MainlinkError::Crypto(error.to_string()))?;
    Ok(MainlinkResponse {
        command: packet.command,
        field2: packet.field2,
        payload,
    })
}

#[derive(Debug, Clone)]
pub struct MainlinkResponse {
    pub command: u32,
    pub field2: Option<u32>,
    pub payload: Vec<u8>,
}
