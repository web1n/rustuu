use bytes::{BufMut, Bytes, BytesMut};

use super::{validate_frame_len, UdpOverTcpError, UDP_OVER_TCP_HEADER_LEN};

/// One complete frame on a UU UDP-over-TCP bridge.
///
/// The router writes the two-byte channel id directly from its little-endian
/// ARM64 object. The length is explicitly network byte order. Keep these
/// byte-order rules separate: the channel id is not a TCP port field.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UdpOverTcpFrame {
    pub channel_id: u16,
    pub body: Bytes,
}

impl UdpOverTcpFrame {
    pub fn new(channel_id: u16, body: impl Into<Bytes>) -> Self {
        Self {
            channel_id,
            body: body.into(),
        }
    }

    pub fn encode(&self) -> Result<Bytes, UdpOverTcpError> {
        let frame_len = UDP_OVER_TCP_HEADER_LEN
            .checked_add(self.body.len())
            .ok_or(UdpOverTcpError::LengthOverflow)?;
        validate_frame_len(frame_len)?;

        let mut output = BytesMut::with_capacity(frame_len);
        output.put_u16(frame_len as u16);
        // The ARM64 router stores this field without htons(). Its wire bytes
        // are therefore little-endian on the analyzed target.
        output.extend_from_slice(&self.channel_id.to_le_bytes());
        output.extend_from_slice(&self.body);
        Ok(output.freeze())
    }
}
