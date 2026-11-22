//! TPROXY UDP-over-TCP fallback data frame.
//!
//! This is the raw `0x11` body emitted by the router's
//! `send_by_udp_broadcast` path. It uses a 16-bit channel id followed by two
//! reserved bytes; it is not the native `[00,17]/[00,19]` MC datagram and it
//! is not the generic 32-bit inner-flow representation.

use bytes::{BufMut, Bytes, BytesMut};

use super::udp_codec::{UdpCodecError, TPROXY_INNER_UDP_HEADER_LEN};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TproxyTcpFallbackUdpFrame {
    pub cid: u16,
    pub peer_addr: [u8; 4],
    pub peer_port: [u8; 2],
    pub payload: Bytes,
}

impl TproxyTcpFallbackUdpFrame {
    pub fn encode(&self) -> Result<Bytes, UdpCodecError> {
        let payload_len = self.payload.len();
        let declared_len = payload_len
            .checked_add(0x0b)
            .ok_or(UdpCodecError::LengthOverflow)?;
        if declared_len > u16::MAX as usize {
            return Err(UdpCodecError::PayloadTooLarge {
                header_len: TPROXY_INNER_UDP_HEADER_LEN,
                actual: payload_len,
                maximum: u16::MAX as usize - TPROXY_INNER_UDP_HEADER_LEN,
            });
        }
        let mut output = BytesMut::with_capacity(TPROXY_INNER_UDP_HEADER_LEN + payload_len);
        output.put_u8(0x11);
        output.put_u16(declared_len as u16);
        output.put_u16(self.cid);
        output.put_u16(0);
        output.put_u8(1);
        output.extend_from_slice(&self.peer_addr);
        output.extend_from_slice(&self.peer_port);
        output.extend_from_slice(&self.payload);
        Ok(output.freeze())
    }

    pub fn decode(input: &[u8]) -> Result<Self, UdpCodecError> {
        if input.len() < TPROXY_INNER_UDP_HEADER_LEN {
            return Err(UdpCodecError::TooShort {
                needed: TPROXY_INNER_UDP_HEADER_LEN,
                actual: input.len(),
            });
        }
        if input[0] != 0x11 {
            return Err(UdpCodecError::InvalidInnerMarker(input[0]));
        }
        let declared_len = u16::from_be_bytes([input[1], input[2]]) as usize;
        let expected_len = declared_len
            .checked_add(3)
            .ok_or(UdpCodecError::LengthOverflow)?;
        if expected_len != input.len() {
            return Err(UdpCodecError::InnerLengthMismatch {
                declared: expected_len,
                actual: input.len(),
            });
        }
        if input[7] != 1 {
            return Err(UdpCodecError::InvalidInnerType(input[7]));
        }
        Ok(Self {
            cid: u16::from_be_bytes(input[3..5].try_into().unwrap()),
            peer_addr: input[8..12].try_into().unwrap(),
            peer_port: input[12..14].try_into().unwrap(),
            payload: Bytes::copy_from_slice(&input[14..]),
        })
    }
}
