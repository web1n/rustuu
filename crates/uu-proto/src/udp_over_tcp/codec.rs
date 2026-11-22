use bytes::{Buf, BytesMut};
use tokio_util::codec::{Decoder, LengthDelimitedCodec};

use super::{validate_frame_len, UdpOverTcpError, UdpOverTcpFrame, UDP_OVER_TCP_MAX_FRAME};

/// Incremental decoder for a TCP stream. It accepts fragmented reads and can
/// return multiple frames when one read contains several bridge frames.
#[derive(Debug)]
pub struct UdpOverTcpCodec {
    buffer: BytesMut,
    codec: LengthDelimitedCodec,
    // LengthDelimitedCodec consumes the prefix before the full frame arrives;
    // keep the declared size to preserve buffered_len()'s wire-byte count.
    pending_frame_len: Option<usize>,
}

impl UdpOverTcpCodec {
    pub fn new() -> Self {
        Self {
            buffer: BytesMut::new(),
            codec: length_codec(),
            pending_frame_len: None,
        }
    }

    pub fn feed(&mut self, input: &[u8]) -> Result<Vec<UdpOverTcpFrame>, UdpOverTcpError> {
        self.buffer.extend_from_slice(input);
        let mut frames = Vec::new();

        loop {
            let frame_len = match self.pending_frame_len {
                Some(frame_len) => frame_len,
                None => {
                    if self.buffer.len() < 2 {
                        break;
                    }
                    let frame_len = u16::from_be_bytes([self.buffer[0], self.buffer[1]]) as usize;
                    validate_frame_len(frame_len)?;
                    self.pending_frame_len = Some(frame_len);
                    frame_len
                }
            };
            let Some(mut frame) = self
                .codec
                .decode(&mut self.buffer)
                .map_err(|_| UdpOverTcpError::LengthOutOfRange(frame_len))?
            else {
                break;
            };
            self.pending_frame_len = None;
            let channel_id = frame.get_u16_le();
            frames.push(UdpOverTcpFrame {
                channel_id,
                body: frame.freeze(),
            });
        }

        Ok(frames)
    }

    pub fn buffered_len(&self) -> usize {
        self.buffer.len()
            + if self.pending_frame_len.is_some() {
                2
            } else {
                0
            }
    }

    pub fn clear(&mut self) {
        self.buffer.clear();
        self.codec = length_codec();
        self.pending_frame_len = None;
    }
}

impl Default for UdpOverTcpCodec {
    fn default() -> Self {
        Self::new()
    }
}

fn length_codec() -> LengthDelimitedCodec {
    LengthDelimitedCodec::builder()
        .length_field_type::<u16>()
        .big_endian()
        // The declared length includes the 2-byte length and 2-byte channel id.
        .length_adjustment(-2)
        .max_frame_length(UDP_OVER_TCP_MAX_FRAME)
        .new_codec()
}
