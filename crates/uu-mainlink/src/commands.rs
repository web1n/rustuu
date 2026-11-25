use serde::Serialize;

use crate::error::MainlinkError;

#[derive(Serialize)]
struct ChannelOpen<'a> {
    session_id: u64,
    dst_ip: &'a str,
    dst_port: u16,
    need_responce: u8,
}

#[derive(Serialize)]
struct ChannelBind {
    session_id: u64,
    channel_id: u32,
}

#[derive(Serialize)]
struct Keepalive<'a> {
    timestamp: &'a str,
}

pub(crate) fn channel_open(
    session_id: u64,
    dst_ip: &str,
    dst_port: u16,
    need_response: u8,
) -> Result<Vec<u8>, MainlinkError> {
    serde_json::to_vec(&ChannelOpen {
        session_id,
        dst_ip,
        dst_port,
        need_responce: need_response,
    })
    .map_err(MainlinkError::Encode)
}

pub(crate) fn channel_bind(session_id: u64, channel_id: u32) -> Result<Vec<u8>, MainlinkError> {
    serde_json::to_vec(&ChannelBind {
        session_id,
        channel_id,
    })
    .map_err(MainlinkError::Encode)
}

pub(crate) fn keepalive(timestamp_secs: u64) -> Result<Vec<u8>, MainlinkError> {
    let timestamp = timestamp_secs.to_string();
    serde_json::to_vec(&Keepalive {
        timestamp: &timestamp,
    })
    .map_err(MainlinkError::Encode)
}

#[cfg(test)]
mod tests {
    use super::{channel_bind, channel_open, keepalive};

    #[test]
    fn channel_open_preserves_the_wire_field_name_and_types() {
        let payload = channel_open(7, "198.51.100.9", 443, 1).unwrap();
        assert_eq!(
            std::str::from_utf8(&payload).unwrap(),
            r#"{"session_id":7,"dst_ip":"198.51.100.9","dst_port":443,"need_responce":1}"#
        );
    }

    #[test]
    fn channel_bind_preserves_the_u32_channel_id() {
        let payload = channel_bind(7, u32::MAX).unwrap();
        assert_eq!(
            std::str::from_utf8(&payload).unwrap(),
            r#"{"session_id":7,"channel_id":4294967295}"#
        );
    }

    #[test]
    fn keepalive_uses_a_string_timestamp() {
        let payload = keepalive(1_735_000_000).unwrap();
        assert_eq!(
            serde_json::from_slice::<serde_json::Value>(&payload).unwrap(),
            serde_json::json!({"timestamp": "1735000000"})
        );
    }
}
