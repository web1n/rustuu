use bytes::{BufMut, Bytes, BytesMut};

use super::{UdpOverTcpError, UDP_OVER_TCP_HEADER_LEN, UDP_OVER_TCP_MAX_FRAME};

/// The inner body shared by the router's raw UDP and UDP-over-TCP paths.
///
/// The IPv4 and port fields are written as the bytes of the native
/// `sockaddr` values observed on ARM64. The channel id is a native little
/// endian field; it is omitted when the outer TCP frame already carries it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UdpChannelBody {
    pub session_marker: u32,
    pub target_ipv4: [u8; 4],
    pub target_port: u16,
    pub channel_id: Option<u16>,
    pub extension: Option<UdpChannelExtension>,
    pub payload: Bytes,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UdpChannelExtension {
    pub channel_sequence: u16,
    pub header_sequence: u16,
}

impl UdpChannelBody {
    pub fn encode(&self, udp_over_tcp: bool) -> Result<Bytes, UdpOverTcpError> {
        let base_len: usize = if udp_over_tcp { 10 } else { 12 };
        let extension_len = if self.extension.is_some() { 5 } else { 0 };
        let body_len = base_len
            .checked_add(extension_len)
            .and_then(|length| length.checked_add(self.payload.len()))
            .ok_or(UdpOverTcpError::LengthOverflow)?;
        let max_len = if udp_over_tcp {
            UDP_OVER_TCP_MAX_FRAME - UDP_OVER_TCP_HEADER_LEN
        } else {
            UDP_OVER_TCP_MAX_FRAME
        };
        if body_len > max_len {
            return Err(UdpOverTcpError::LengthOutOfRange(body_len));
        }

        let mut output = BytesMut::with_capacity(body_len);
        output.put_u32(self.session_marker);
        output.extend_from_slice(&self.target_ipv4);
        output.put_u16(self.target_port);
        if !udp_over_tcp {
            let channel_id = self.channel_id.ok_or(UdpOverTcpError::MissingChannelId)?;
            output.extend_from_slice(&channel_id.to_le_bytes());
        }
        if let Some(extension) = self.extension {
            output.put_u8(0x80);
            output.put_u16(extension.channel_sequence);
            output.put_u16(extension.header_sequence);
        }
        output.extend_from_slice(&self.payload);
        Ok(output.freeze())
    }

    pub fn decode(
        input: &[u8],
        udp_over_tcp: bool,
        extended_header: bool,
    ) -> Result<Self, UdpOverTcpError> {
        let base_len: usize = if udp_over_tcp { 10 } else { 12 };
        let extension_len = if extended_header { 5 } else { 0 };
        let max_len = if udp_over_tcp {
            UDP_OVER_TCP_MAX_FRAME - UDP_OVER_TCP_HEADER_LEN
        } else {
            UDP_OVER_TCP_MAX_FRAME
        };
        if input.len() > max_len {
            return Err(UdpOverTcpError::LengthOutOfRange(input.len()));
        }
        if input.len() < base_len + extension_len {
            return Err(UdpOverTcpError::BodyTooShort {
                needed: base_len + extension_len,
                actual: input.len(),
            });
        }
        let session_marker = u32::from_be_bytes(input[0..4].try_into().unwrap());
        let target_ipv4 = input[4..8].try_into().unwrap();
        let target_port = u16::from_be_bytes(input[8..10].try_into().unwrap());
        let channel_id = if udp_over_tcp {
            None
        } else {
            Some(u16::from_le_bytes(input[10..12].try_into().unwrap()))
        };
        let (extension, payload_offset) = if extended_header {
            if input[base_len] != 0x80 {
                return Err(UdpOverTcpError::InvalidExtensionMarker(input[base_len]));
            }
            (
                Some(UdpChannelExtension {
                    channel_sequence: u16::from_be_bytes(
                        input[base_len + 1..base_len + 3].try_into().unwrap(),
                    ),
                    header_sequence: u16::from_be_bytes(
                        input[base_len + 3..base_len + 5].try_into().unwrap(),
                    ),
                }),
                base_len + 5,
            )
        } else {
            (None, base_len)
        };
        Ok(Self {
            session_marker,
            target_ipv4,
            target_port,
            channel_id,
            extension,
            payload: Bytes::copy_from_slice(&input[payload_offset..]),
        })
    }
}
