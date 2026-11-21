//! Raw post-authentication TPROXY header framing.
//!
//! The router's UDP-over-TCP fallback writes a complete
//! `type + be16(body_len) + body` header directly to the authenticated TCP
//! stream. It is separate from the authentication framing.

use bytes::{Buf, BufMut, Bytes, BytesMut};

use super::tproxy_frame::TPROXY_HEADER_FRAME_LEN;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TproxyHeaderFrame {
    pub message_type: u8,
    pub body: Bytes,
}

impl TproxyHeaderFrame {
    pub fn new(message_type: u8, body: impl Into<Bytes>) -> Self {
        Self {
            message_type,
            body: body.into(),
        }
    }

    pub fn encode(&self, xor_key: Option<u8>) -> Result<Bytes, TproxyHeaderFrameError> {
        if self.body.len() > u16::MAX as usize {
            return Err(TproxyHeaderFrameError::PayloadTooLarge(self.body.len()));
        }
        let mut output = BytesMut::with_capacity(TPROXY_HEADER_FRAME_LEN + self.body.len());
        output.put_u8(self.message_type);
        output.put_u16(self.body.len() as u16);
        output.extend_from_slice(&self.body);
        if let Some(xor_key) = xor_key {
            for byte in &mut output[TPROXY_HEADER_FRAME_LEN..] {
                *byte ^= xor_key;
            }
        }
        Ok(output.freeze())
    }

    pub fn decode(input: &[u8], xor_key: Option<u8>) -> Result<Self, TproxyHeaderFrameError> {
        let frame_len = Self::frame_len(input)?.ok_or(TproxyHeaderFrameError::Truncated {
            needed: TPROXY_HEADER_FRAME_LEN,
            actual: input.len(),
        })?;
        if input.len() != frame_len {
            return Err(TproxyHeaderFrameError::LengthMismatch {
                expected: frame_len,
                actual: input.len(),
            });
        }
        let message_type = input[0];
        let mut body = BytesMut::from(&input[TPROXY_HEADER_FRAME_LEN..]);
        if let Some(xor_key) = xor_key.filter(|key| *key != 0) {
            for byte in &mut body[..] {
                *byte ^= xor_key;
            }
        }
        Ok(Self {
            message_type,
            body: body.freeze(),
        })
    }

    fn decode_complete(mut frame: BytesMut, xor_key: Option<u8>) -> Self {
        let message_type = frame[0];
        frame.advance(TPROXY_HEADER_FRAME_LEN);
        if let Some(xor_key) = xor_key.filter(|key| *key != 0) {
            for byte in &mut frame[..] {
                *byte ^= xor_key;
            }
        }
        Self {
            message_type,
            body: frame.freeze(),
        }
    }

    pub fn frame_len(input: &[u8]) -> Result<Option<usize>, TproxyHeaderFrameError> {
        if input.len() < TPROXY_HEADER_FRAME_LEN {
            return Ok(None);
        }
        let body_len = u16::from_be_bytes([input[1], input[2]]) as usize;
        Ok(Some(
            TPROXY_HEADER_FRAME_LEN
                .checked_add(body_len)
                .ok_or(TproxyHeaderFrameError::LengthOverflow)?,
        ))
    }
}

#[derive(Debug, Default)]
pub struct TproxyHeaderFrameCodec {
    buffer: BytesMut,
    xor_key: Option<u8>,
}

impl TproxyHeaderFrameCodec {
    pub fn new(xor_key: Option<u8>) -> Self {
        Self {
            buffer: BytesMut::new(),
            xor_key,
        }
    }

    pub fn feed(&mut self, input: &[u8]) -> Result<Vec<TproxyHeaderFrame>, TproxyHeaderFrameError> {
        self.buffer.extend_from_slice(input);
        let mut frames = Vec::new();
        while let Some(frame_len) = TproxyHeaderFrame::frame_len(&self.buffer)? {
            if self.buffer.len() < frame_len {
                break;
            }
            let frame = self.buffer.split_to(frame_len);
            frames.push(TproxyHeaderFrame::decode_complete(frame, self.xor_key));
        }
        Ok(frames)
    }

    pub fn buffered_len(&self) -> usize {
        self.buffer.len()
    }
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum TproxyHeaderFrameError {
    #[error("TPROXY header frame payload is too large: {0}")]
    PayloadTooLarge(usize),
    #[error("TPROXY header frame length overflow")]
    LengthOverflow,
    #[error("TPROXY header frame is truncated: need {needed}, got {actual}")]
    Truncated { needed: usize, actual: usize },
    #[error("TPROXY header frame length mismatch: expected {expected}, got {actual}")]
    LengthMismatch { expected: usize, actual: usize },
}
