use bytes::{BufMut, Bytes, BytesMut};

use super::{UdpCodecError, UdpFlow, TPROXY_UDP_MC_HEADER_LEN, TPROXY_UDP_MC_TS_HEADER_LEN};

/// Low-level metadata for t2p::TproxyUdpMcCodec.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TproxyUdpPacket {
    pub field2: u32,
    pub field6: u32,
    pub field11: [u8; 4],
    pub field15: [u8; 2],
    pub sequence: u32,
    pub timestamp: Option<u16>,
    pub payload: Bytes,
}

impl TproxyUdpPacket {
    pub fn flow(&self) -> UdpFlow {
        UdpFlow {
            cid: self.field6,
            peer_addr: self.field11,
            peer_port: self.field15,
            payload: self.payload.clone(),
        }
    }

    pub fn from_flow(
        flow: &UdpFlow,
        bridge_field: u32,
        sequence: u32,
        timestamp: Option<u16>,
    ) -> Self {
        Self {
            field2: bridge_field,
            field6: flow.cid,
            field11: flow.peer_addr,
            field15: flow.peer_port,
            sequence,
            timestamp,
            payload: flow.payload.clone(),
        }
    }

    pub fn encode(&self) -> Result<Bytes, UdpCodecError> {
        let header_len = if self.timestamp.is_some() {
            TPROXY_UDP_MC_TS_HEADER_LEN
        } else {
            TPROXY_UDP_MC_HEADER_LEN
        };
        let maximum_payload = u16::MAX as usize - header_len;
        if self.payload.len() > maximum_payload {
            return Err(UdpCodecError::PayloadTooLarge {
                header_len,
                actual: self.payload.len(),
                maximum: maximum_payload,
            });
        }
        let total_len = header_len
            .checked_add(self.payload.len())
            .ok_or(UdpCodecError::LengthOverflow)?;
        let mut output = BytesMut::with_capacity(total_len);
        output.extend_from_slice(if self.timestamp.is_some() {
            &[0, 0x19]
        } else {
            &[0, 0x17]
        });
        output.put_u32(self.field2);
        output.put_u32(self.field6);
        output.put_u8(1);
        output.extend_from_slice(&self.field11);
        output.extend_from_slice(&self.field15);
        output.put_u32(self.sequence);
        if let Some(timestamp) = self.timestamp {
            output.put_u16(timestamp);
        }
        output.extend_from_slice(&self.payload);
        Ok(output.freeze())
    }

    pub fn decode(input: &[u8]) -> Result<Self, UdpCodecError> {
        if input.len() < TPROXY_UDP_MC_HEADER_LEN {
            return Err(UdpCodecError::TooShort {
                needed: TPROXY_UDP_MC_HEADER_LEN,
                actual: input.len(),
            });
        }
        let marker = [input[0], input[1]];
        let timestamp = match marker {
            [0, 0x17] => None,
            [0, 0x19] => {
                if input.len() < TPROXY_UDP_MC_TS_HEADER_LEN {
                    return Err(UdpCodecError::TooShort {
                        needed: TPROXY_UDP_MC_TS_HEADER_LEN,
                        actual: input.len(),
                    });
                }
                Some(u16::from_be_bytes([input[21], input[22]]))
            }
            marker => return Err(UdpCodecError::InvalidTproxyMarker(marker)),
        };
        let header_len = if timestamp.is_some() {
            TPROXY_UDP_MC_TS_HEADER_LEN
        } else {
            TPROXY_UDP_MC_HEADER_LEN
        };
        if input[10] != 1 {
            return Err(UdpCodecError::InvalidTproxyFlag(input[10]));
        }
        Ok(Self {
            field2: u32::from_be_bytes(input[2..6].try_into().unwrap()),
            field6: u32::from_be_bytes(input[6..10].try_into().unwrap()),
            field11: input[11..15].try_into().unwrap(),
            field15: input[15..17].try_into().unwrap(),
            sequence: u32::from_be_bytes(input[17..21].try_into().unwrap()),
            timestamp,
            payload: Bytes::copy_from_slice(&input[header_len..]),
        })
    }
}

/// A native TPROXY UDP datagram before choosing the data/control handler.
///
/// The `[00,10]` and `[00,20]` packets are observed control/timestamp
/// datagrams, not MC data frames. Their internal fields are intentionally kept
/// opaque until the binary analysis closes them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TproxyUdpDatagram {
    Data(TproxyUdpPacket),
    Control {
        marker: [u8; 2],
        bridge_field: u32,
        payload: Bytes,
    },
    Unknown {
        marker: [u8; 2],
        payload: Bytes,
    },
}

impl TproxyUdpDatagram {
    pub fn decode(input: &[u8]) -> Result<Self, UdpCodecError> {
        if input.len() < 2 {
            return Err(UdpCodecError::TooShort {
                needed: 2,
                actual: input.len(),
            });
        }
        let marker = [input[0], input[1]];
        match marker {
            [0, 0x17] | [0, 0x19] => Ok(Self::Data(TproxyUdpPacket::decode(input)?)),
            [0, 0x10] | [0, 0x20] => {
                if input.len() < 6 {
                    return Err(UdpCodecError::TooShort {
                        needed: 6,
                        actual: input.len(),
                    });
                }
                Ok(Self::Control {
                    marker,
                    bridge_field: u32::from_be_bytes(input[2..6].try_into().unwrap()),
                    payload: Bytes::copy_from_slice(&input[6..]),
                })
            }
            _ => Ok(Self::Unknown {
                marker,
                payload: Bytes::copy_from_slice(&input[2..]),
            }),
        }
    }
}
