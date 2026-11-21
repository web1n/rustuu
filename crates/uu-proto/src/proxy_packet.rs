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
    #[error("UDP bridge session id {0} does not fit the router's 32-bit field")]
    SessionIdOutOfRange(u64),
    #[error("UDP bridge id {0} does not fit the router's 16-bit field")]
    BridgeIdOutOfRange(u32),
    #[error("UDP bridge handshake exceeds the maximum frame size")]
    BridgeHandshakeTooLarge,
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

#[derive(Serialize)]
struct TcpBridgeHandshake {
    session_id: u32,
    channel_id: u32,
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

pub fn encode_tcp_bridge_handshake_checked(
    session_id: u64,
    bridge_id: u32,
) -> Result<Bytes, ProxyPacketError> {
    let session_id =
        u32::try_from(session_id).map_err(|_| ProxyPacketError::SessionIdOutOfRange(session_id))?;
    if bridge_id > u32::from(u16::MAX) {
        return Err(ProxyPacketError::BridgeIdOutOfRange(bridge_id));
    }
    let json = serde_json::to_vec(&TcpBridgeHandshake {
        session_id,
        channel_id: bridge_id,
    })?;
    let packet = encode(14, &json, None);
    crate::frame::encode_length_prefixed(&packet, crate::frame::DEFAULT_MAX_FRAME)
        .map_err(|_| ProxyPacketError::BridgeHandshakeTooLarge)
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::generated::ProxyPacket;

    #[test]
    fn decodes_typed_command9_reply() {
        let body = encode(9, br#"{"result":7}"#, None);
        assert_eq!(
            decode_command9_reply(&body).unwrap(),
            Command9Reply { result: 7 }
        );
    }

    #[test]
    fn tcp_bridge_handshake_uses_the_common_length_prefix() {
        let frame = encode_tcp_bridge_handshake_checked(7, 0x1234).unwrap();
        let body_len = u32::from_be_bytes(frame[..4].try_into().unwrap()) as usize;
        assert_eq!(body_len, frame.len() - 4);
        let packet = ProxyPacket::decode(&frame[4..]).unwrap();
        assert_eq!(packet.command, Some(14));
        assert_eq!(
            serde_json::from_slice::<serde_json::Value>(packet.encrypted.as_deref().unwrap())
                .unwrap(),
            serde_json::json!({"session_id": 7, "channel_id": 0x1234})
        );
    }

    #[test]
    fn tcp_bridge_handshake_checks_router_id_width_boundaries() {
        let frame = encode_tcp_bridge_handshake_checked(u32::MAX as u64, u16::MAX as u32).unwrap();
        let packet = ProxyPacket::decode(&frame[4..]).unwrap();
        assert_eq!(
            serde_json::from_slice::<serde_json::Value>(packet.encrypted.as_deref().unwrap())
                .unwrap(),
            serde_json::json!({"session_id": u32::MAX, "channel_id": u16::MAX})
        );

        assert!(matches!(
            encode_tcp_bridge_handshake_checked(u64::from(u32::MAX) + 1, 1),
            Err(ProxyPacketError::SessionIdOutOfRange(_))
        ));
        assert!(matches!(
            encode_tcp_bridge_handshake_checked(1, u32::from(u16::MAX) + 1),
            Err(ProxyPacketError::BridgeIdOutOfRange(_))
        ));
    }

    #[test]
    fn rejects_wrong_command_and_missing_result() {
        let wrong_command = encode(8, br#"{"result":0}"#, None);
        assert_eq!(
            decode_command9_reply(&wrong_command)
                .unwrap_err()
                .to_string(),
            "proxy packet command mismatch: expected 9, got 8"
        );

        let missing_result = encode(9, br#"{"status":"ok"}"#, None);
        assert_eq!(
            decode_command9_reply(&missing_result)
                .unwrap_err()
                .to_string(),
            "command 9 JSON payload has no integer result"
        );
    }
}
