use bytes::{Buf, BufMut, Bytes, BytesMut};
use thiserror::Error;
use tokio_util::codec::{Decoder, LengthDelimitedCodec};

pub const DEFAULT_MAX_FRAME: usize = 5 * 1024 * 1024;
pub const LENGTH_PREFIX_LEN: usize = 4;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Frame {
    pub message_type: u32,
    pub body: Bytes,
}

impl Frame {
    pub fn encode(&self, max_frame: usize) -> Result<Bytes, FrameError> {
        let total_length = 4usize
            .checked_add(self.body.len())
            .ok_or(FrameError::LengthOverflow)?;
        let mut body = BytesMut::with_capacity(total_length);
        body.put_u32(self.message_type);
        body.extend_from_slice(&self.body);
        encode_length_prefixed(&body, max_frame)
    }
}

pub fn encode_length_prefixed(body: &[u8], max_frame: usize) -> Result<Bytes, FrameError> {
    validate_body_length(body.len(), max_frame)?;
    let capacity = LENGTH_PREFIX_LEN
        .checked_add(body.len())
        .ok_or(FrameError::LengthOverflow)?;
    let mut output = BytesMut::with_capacity(capacity);
    output.put_u32(body.len() as u32);
    output.extend_from_slice(body);
    Ok(output.freeze())
}

fn validate_body_length(body_len: usize, max_frame: usize) -> Result<usize, FrameError> {
    if body_len > max_frame || body_len > u32::MAX as usize {
        return Err(FrameError::LengthOutOfRange(body_len));
    }
    Ok(body_len)
}

#[derive(Debug, Error, PartialEq, Eq)]
pub enum FrameError {
    #[error("frame length overflow")]
    LengthOverflow,
    #[error("frame length {0} is outside the allowed range")]
    LengthOutOfRange(usize),
}

/// Codec for the ordinary `be32 length + body` framing used by control,
/// mainlink, and command-9 replies.
///
/// This codec deliberately knows nothing about protobuf, JSON, command
/// numbers, or encryption. Those layers validate the returned body after the
/// transport framing has been removed.
#[derive(Debug)]
pub struct LengthPrefixedCodec {
    buffer: BytesMut,
    codec: LengthDelimitedCodec,
    max_frame: usize,
}

impl LengthPrefixedCodec {
    pub fn new(max_frame: usize) -> Self {
        Self {
            buffer: BytesMut::new(),
            codec: LengthDelimitedCodec::builder()
                .length_field_type::<u32>()
                .big_endian()
                .max_frame_length(max_frame)
                .new_codec(),
            max_frame,
        }
    }

    /// Return the body length declared by a complete four-byte prefix.
    pub fn body_length(prefix: &[u8], max_frame: usize) -> Result<Option<usize>, FrameError> {
        if prefix.len() < LENGTH_PREFIX_LEN {
            return Ok(None);
        }
        let body_len = u32::from_be_bytes(prefix[..LENGTH_PREFIX_LEN].try_into().unwrap()) as usize;
        Ok(Some(validate_body_length(body_len, max_frame)?))
    }

    /// Feed arbitrary chunks and return every complete body currently
    /// available. Extra bytes remain buffered for the next call.
    pub fn feed(&mut self, input: &[u8]) -> Result<Vec<Bytes>, FrameError> {
        self.buffer.extend_from_slice(input);
        let mut frames = Vec::new();
        loop {
            let Some(body) = self
                .codec
                .decode(&mut self.buffer)
                .map_err(|_| self.codec_error())?
            else {
                break;
            };
            frames.push(body.freeze());
        }
        Ok(frames)
    }

    fn codec_error(&self) -> FrameError {
        match Self::body_length(&self.buffer, self.max_frame) {
            Err(error) => error,
            _ => FrameError::LengthOverflow,
        }
    }

    /// Inspect the first buffered prefix without consuming it.
    pub fn pending_body_len(&self) -> Result<Option<usize>, FrameError> {
        Self::body_length(&self.buffer, self.max_frame)
    }

    pub fn buffered_len(&self) -> usize {
        self.buffer.len()
    }
}

impl Default for LengthPrefixedCodec {
    fn default() -> Self {
        Self::new(DEFAULT_MAX_FRAME)
    }
}

#[derive(Debug)]
pub struct FrameCodec {
    length_prefixed: LengthPrefixedCodec,
}

impl Default for FrameCodec {
    fn default() -> Self {
        Self::new(DEFAULT_MAX_FRAME)
    }
}

impl FrameCodec {
    pub fn new(max_frame: usize) -> Self {
        Self {
            length_prefixed: LengthPrefixedCodec::new(max_frame),
        }
    }

    pub fn feed(&mut self, input: &[u8]) -> Result<Vec<Frame>, FrameError> {
        let bodies = self.length_prefixed.feed(input)?;
        let mut frames = Vec::with_capacity(bodies.len());
        for mut body in bodies {
            if body.len() < 4 {
                return Err(FrameError::LengthOutOfRange(body.len()));
            }
            let message_type = body.get_u32();
            frames.push(Frame { message_type, body });
        }
        Ok(frames)
    }

    pub fn buffered_len(&self) -> usize {
        self.length_prefixed.buffered_len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn length_prefixed_codec_handles_fragments_and_multiple_bodies() {
        let first = encode_length_prefixed(b"one", 64).unwrap();
        let second = encode_length_prefixed(b"two", 64).unwrap();
        let mut wire = first.to_vec();
        wire.extend_from_slice(&second);

        let mut codec = LengthPrefixedCodec::new(64);
        assert!(codec.feed(&wire[..2]).unwrap().is_empty());
        assert!(codec.feed(&wire[2..6]).unwrap().is_empty());
        assert_eq!(
            codec.feed(&wire[6..]).unwrap(),
            vec![Bytes::from_static(b"one"), Bytes::from_static(b"two"),]
        );
        assert_eq!(codec.buffered_len(), 0);
    }

    #[test]
    fn length_prefixed_codec_rejects_oversized_declared_body() {
        let mut codec = LengthPrefixedCodec::new(3);
        assert_eq!(
            codec.feed(&[0, 0, 0, 4]).unwrap_err(),
            FrameError::LengthOutOfRange(4)
        );
    }

    #[test]
    fn frame_codec_rejects_bodies_shorter_than_the_message_type() {
        for body_len in 1..4u8 {
            let mut codec = FrameCodec::new(64);
            let mut wire = vec![0, 0, 0, body_len];
            wire.resize(4 + usize::from(body_len), 0);
            assert_eq!(
                codec.feed(&wire).unwrap_err(),
                FrameError::LengthOutOfRange(body_len as usize)
            );
        }
    }

    #[test]
    fn frame_codec_reuses_length_prefixed_codec_for_message_frames() {
        let frame = Frame {
            message_type: 7,
            body: Bytes::from_static(b"body"),
        };
        let encoded = frame.encode(64).unwrap();
        let mut codec = FrameCodec::new(64);
        assert_eq!(codec.feed(&encoded[..3]).unwrap(), Vec::new());
        assert_eq!(codec.feed(&encoded[3..]).unwrap(), vec![frame]);
    }
}
