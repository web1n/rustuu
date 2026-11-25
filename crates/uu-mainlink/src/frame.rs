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

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct UdpCapabilities {
    pub udp_header_extend_size: Option<u32>,
    pub udp_over_tcp: Option<bool>,
    pub use_new_udp_proto: Option<bool>,
    pub support_kcp: Option<bool>,
    pub support_pure_grp: Option<bool>,
    pub support_grp_conv: Option<bool>,
    pub support_channel_quality_report: Option<bool>,
}

impl MainlinkResponse {
    fn json(&self) -> Result<serde_json::Value, MainlinkError> {
        serde_json::from_slice(&self.payload)
            .map_err(|error| MainlinkError::Response(error.to_string()))
    }

    /// Parse the login metadata in one pass for callers that consume several
    /// fields from the same response.
    pub fn login_metadata(&self) -> Result<MainlinkLoginMetadata, MainlinkError> {
        let value = self.json()?;
        Ok(MainlinkLoginMetadata {
            result: value.get("result").and_then(serde_json::Value::as_u64),
            session_id: value.get("session_id").and_then(serde_json::Value::as_u64),
            xor_key: parse_xor_key(&value),
            udp_capabilities: parse_udp_capabilities(&value),
        })
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MainlinkLoginMetadata {
    result: Option<u64>,
    session_id: Option<u64>,
    xor_key: Option<u8>,
    udp_capabilities: UdpCapabilities,
}

impl MainlinkLoginMetadata {
    pub fn result(&self) -> Result<u64, MainlinkError> {
        self.result
            .ok_or_else(|| MainlinkError::Response("response has no result".to_string()))
    }

    pub fn session_id(&self) -> Result<u64, MainlinkError> {
        self.session_id
            .ok_or_else(|| MainlinkError::Response("response has no session_id".to_string()))
    }

    pub fn xor_key(&self) -> Option<u8> {
        self.xor_key
    }

    pub fn udp_capabilities(&self) -> &UdpCapabilities {
        &self.udp_capabilities
    }
}

fn parse_xor_key(value: &serde_json::Value) -> Option<u8> {
    let enabled = match value.get("encrypt_method") {
        Some(value) => value
            .as_str()
            .map(|method| method.eq_ignore_ascii_case("xor"))
            .or_else(|| value.as_u64().map(|method| matches!(method, 1 | 2)))
            .unwrap_or(false),
        None => false,
    };
    if !enabled {
        return None;
    }
    let value = value.get("encrypt_key")?;
    if let Some(number) = value.as_u64() {
        return u8::try_from(number).ok();
    }
    let text = value.as_str()?;
    let bytes = hex::decode(text).unwrap_or_else(|_| text.as_bytes().to_vec());
    bytes.first().copied()
}

fn parse_udp_capabilities(value: &serde_json::Value) -> UdpCapabilities {
    UdpCapabilities {
        udp_header_extend_size: optional_u32(value.get("udp_header_extend_size")),
        udp_over_tcp: optional_flag(value.get("udp_over_tcp")),
        use_new_udp_proto: optional_flag(value.get("use_new_udp_proto")),
        support_kcp: optional_flag(value.get("support_kcp")),
        support_pure_grp: optional_flag(value.get("support_pure_grp")),
        support_grp_conv: optional_flag(value.get("support_grp_conv")),
        support_channel_quality_report: optional_flag(value.get("support_channel_quality_report")),
    }
}

fn optional_u32(value: Option<&serde_json::Value>) -> Option<u32> {
    value
        .and_then(serde_json::Value::as_u64)
        .and_then(|value| u32::try_from(value).ok())
}

fn optional_flag(value: Option<&serde_json::Value>) -> Option<bool> {
    let value = value?;
    value
        .as_bool()
        .or_else(|| value.as_u64().map(|value| value != 0))
}

#[cfg(test)]
mod tests {
    use super::{MainlinkError, MainlinkResponse, UdpCapabilities};

    fn response(payload: &[u8]) -> MainlinkResponse {
        MainlinkResponse {
            command: 1,
            field2: Some(7),
            payload: payload.to_vec(),
        }
    }

    #[test]
    fn parses_login_fields_and_preserves_optional_capability_values() {
        let response = response(
            br#"{"result":0,"session_id":4294967297,"encrypt_method":2,"encrypt_key":"5a","udp_header_extend_size":37,"udp_over_tcp":true,"use_new_udp_proto":1,"support_kcp":0,"support_pure_grp":false,"support_grp_conv":2,"support_channel_quality_report":"yes"}"#,
        );
        let metadata = response.login_metadata().unwrap();
        assert_eq!(metadata.result().unwrap(), 0);
        assert_eq!(metadata.session_id().unwrap(), 4_294_967_297);
        assert_eq!(metadata.xor_key(), Some(0x5a));
        assert_eq!(
            metadata.udp_capabilities(),
            &UdpCapabilities {
                udp_header_extend_size: Some(37),
                udp_over_tcp: Some(true),
                use_new_udp_proto: Some(true),
                support_kcp: Some(false),
                support_pure_grp: Some(false),
                support_grp_conv: Some(true),
                support_channel_quality_report: None,
            }
        );
    }

    #[test]
    fn reports_missing_required_login_fields_and_invalid_json() {
        let missing = response(br#"{"session_id":7}"#).login_metadata().unwrap();
        assert!(
            matches!(missing.result(), Err(MainlinkError::Response(message)) if message == "response has no result")
        );
        assert_eq!(missing.session_id().unwrap(), 7);

        let empty = response(br#"{}"#).login_metadata().unwrap();
        assert!(
            matches!(empty.session_id(), Err(MainlinkError::Response(message)) if message == "response has no session_id")
        );

        assert!(matches!(
            response(b"not json").login_metadata(),
            Err(MainlinkError::Response(_))
        ));
    }
}
