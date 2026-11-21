use bytes::Bytes;
use prost::Message;
use serde::Serialize;
use thiserror::Error;

use crate::generated::ProxyPacket as WireProxyPacket;

#[derive(Debug, Error)]
pub enum ProxyPacketError {
    #[error("protobuf decode failed: {0}")]
    Decode(#[from] prost::DecodeError),
    #[error("proxy packet is missing command")]
    MissingCommand,
    #[error("proxy packet is missing encrypted payload")]
    MissingPayload,
    #[error("proxy packet command mismatch: expected {expected}, got {actual}")]
    UnexpectedCommand { expected: u32, actual: u32 },
    #[error("command 9 JSON payload has no integer result")]
    MissingResult,
    #[error("proxy packet JSON decode failed: {0}")]
    Json(#[from] serde_json::Error),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Command9Reply {
    pub result: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DecodedProxyPacket {
    pub command: u32,
    pub field2: Option<u32>,
    pub encrypted: Vec<u8>,
}

pub fn encode(command: u32, encrypted: &[u8], field2: Option<u32>) -> Bytes {
    WireProxyPacket {
        command: Some(command),
        field2,
        encrypted: Some(encrypted.to_vec()),
    }
    .encode_to_vec()
    .into()
}

pub fn decode_complete(body: &[u8]) -> Result<DecodedProxyPacket, ProxyPacketError> {
    let packet = WireProxyPacket::decode(body)?;
    Ok(DecodedProxyPacket {
        command: packet.command.ok_or(ProxyPacketError::MissingCommand)?,
        field2: packet.field2,
        encrypted: packet.encrypted.ok_or(ProxyPacketError::MissingPayload)?,
    })
}

pub fn decode(body: &[u8]) -> Result<WireProxyPacket, ProxyPacketError> {
    let packet = decode_complete(body)?;
    Ok(WireProxyPacket {
        command: Some(packet.command),
        field2: packet.field2,
        encrypted: Some(packet.encrypted),
    })
}

pub fn decode_command9_reply(body: &[u8]) -> Result<Command9Reply, ProxyPacketError> {
    let packet = decode_complete(body)?;
    let actual = packet.command;
    if actual != 9 {
        return Err(ProxyPacketError::UnexpectedCommand {
            expected: 9,
            actual,
        });
    }
    let json: serde_json::Value = serde_json::from_slice(&packet.encrypted)?;
    let result = json
        .get("result")
        .and_then(serde_json::Value::as_i64)
        .ok_or(ProxyPacketError::MissingResult)?;
    Ok(Command9Reply { result })
}
