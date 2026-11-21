use bytes::{Buf, BufMut, Bytes, BytesMut};
use thiserror::Error;

use super::TPROXY_FRAME_HEADER_LEN;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TproxyFrame {
    pub packet_type: u8,
    pub encrypt_method: u8,
    pub body: Bytes,
}

impl TproxyFrame {
    pub fn new(packet_type: u8, encrypt_method: u8, body: impl Into<Bytes>) -> Self {
        Self {
            packet_type,
            encrypt_method,
            body: body.into(),
        }
    }

    pub fn encode(&self) -> Result<Bytes, TproxyFrameError> {
        let declared_len = self
            .body
            .len()
            .checked_add(1)
            .ok_or(TproxyFrameError::LengthOverflow)?;
        if declared_len > u16::MAX as usize {
            return Err(TproxyFrameError::LengthOutOfRange(declared_len));
        }
        let mut output = BytesMut::with_capacity(TPROXY_FRAME_HEADER_LEN + self.body.len());
        output.put_u8(self.packet_type);
        output.put_u16(declared_len as u16);
        output.put_u8(self.encrypt_method);
        output.extend_from_slice(&self.body);
        Ok(output.freeze())
    }

    pub fn decode(input: &[u8]) -> Result<Self, TproxyFrameError> {
        if input.len() < TPROXY_FRAME_HEADER_LEN {
            return Err(TproxyFrameError::Truncated {
                needed: TPROXY_FRAME_HEADER_LEN,
                actual: input.len(),
            });
        }
        let declared_len = u16::from_be_bytes([input[1], input[2]]) as usize;
        if declared_len == 0 {
            return Err(TproxyFrameError::LengthOutOfRange(declared_len));
        }
        let frame_len = 3usize
            .checked_add(declared_len)
            .ok_or(TproxyFrameError::LengthOverflow)?;
        if input.len() < frame_len {
            return Err(TproxyFrameError::Truncated {
                needed: frame_len,
                actual: input.len(),
            });
        }
        Ok(Self {
            packet_type: input[0],
            encrypt_method: input[3],
            body: Bytes::copy_from_slice(&input[4..frame_len]),
        })
    }

    fn decode_complete(mut frame: BytesMut) -> Self {
        let packet_type = frame[0];
        let encrypt_method = frame[3];
        frame.advance(TPROXY_FRAME_HEADER_LEN);
        Self {
            packet_type,
            encrypt_method,
            body: frame.freeze(),
        }
    }

    pub fn frame_len(input: &[u8]) -> Result<Option<usize>, TproxyFrameError> {
        if input.len() < 3 {
            return Ok(None);
        }
        let declared_len = u16::from_be_bytes([input[1], input[2]]) as usize;
        if declared_len == 0 {
            return Err(TproxyFrameError::LengthOutOfRange(declared_len));
        }
        Ok(Some(
            3usize
                .checked_add(declared_len)
                .ok_or(TproxyFrameError::LengthOverflow)?,
        ))
    }
}

#[derive(Debug, Default)]
pub struct TproxyFrameCodec {
    buffer: BytesMut,
}

impl TproxyFrameCodec {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn feed(&mut self, input: &[u8]) -> Result<Vec<TproxyFrame>, TproxyFrameError> {
        self.feed_with_xor(input, None)
    }

    /// Feed bytes from an authenticated TPROXY stream.
    ///
    /// The native implementation leaves the first three bytes of every
    /// frame untouched and XORs the encrypt-method byte plus body. Applying
    /// the transform after a complete frame has been assembled keeps the
    /// stream length parser operating on the clear header.
    pub fn feed_authenticated(
        &mut self,
        input: &[u8],
        xor_key: u8,
    ) -> Result<Vec<TproxyFrame>, TproxyFrameError> {
        self.feed_with_xor(input, Some(xor_key))
    }

    fn feed_with_xor(
        &mut self,
        input: &[u8],
        xor_key: Option<u8>,
    ) -> Result<Vec<TproxyFrame>, TproxyFrameError> {
        self.buffer.extend_from_slice(input);
        let mut frames = Vec::new();
        while let Some(frame_len) = TproxyFrame::frame_len(&self.buffer)? {
            if self.buffer.len() < frame_len {
                break;
            }
            let mut frame = self.buffer.split_to(frame_len);
            if let Some(xor_key) = xor_key {
                xor_authenticated_frame(&mut frame, xor_key)?;
            }
            frames.push(TproxyFrame::decode_complete(frame));
        }
        Ok(frames)
    }

    pub fn buffered_len(&self) -> usize {
        self.buffer.len()
    }

    pub fn clear(&mut self) {
        self.buffer.clear();
    }
}

/// Apply the authentication-frame XOR to the part after the first three
/// bytes. The type and big-endian length are intentionally untouched; the
/// encrypt-method byte is included in this authentication frame's XOR
/// region by the native code.
pub fn xor_authenticated_frame(frame: &mut [u8], xor_key: u8) -> Result<(), TproxyFrameError> {
    let Some(frame_len) = TproxyFrame::frame_len(frame)? else {
        return Err(TproxyFrameError::Truncated {
            needed: 3,
            actual: frame.len(),
        });
    };
    if frame.len() < frame_len {
        return Err(TproxyFrameError::Truncated {
            needed: frame_len,
            actual: frame.len(),
        });
    }
    if xor_key != 0 {
        for byte in &mut frame[3..frame_len] {
            *byte ^= xor_key;
        }
    }
    Ok(())
}

#[derive(Debug, Error, PartialEq, Eq)]
pub enum TproxyFrameError {
    #[error("TPROXY frame length overflow")]
    LengthOverflow,
    #[error("TPROXY frame declared length {0} is outside 1..=65535")]
    LengthOutOfRange(usize),
    #[error("TPROXY frame is truncated: need {needed}, got {actual}")]
    Truncated { needed: usize, actual: usize },
}
