mod body;
mod codec;
mod error;
mod frame;

#[cfg(test)]
mod tests;

pub use body::{UdpChannelBody, UdpChannelExtension};
pub use codec::UdpOverTcpCodec;
pub use error::UdpOverTcpError;
pub use frame::UdpOverTcpFrame;

pub const UDP_OVER_TCP_MAX_FRAME: usize = 0x2000;
pub const UDP_OVER_TCP_HEADER_LEN: usize = 4;

pub(super) fn validate_frame_len(frame_len: usize) -> Result<(), UdpOverTcpError> {
    if !(UDP_OVER_TCP_HEADER_LEN..=UDP_OVER_TCP_MAX_FRAME).contains(&frame_len) {
        return Err(UdpOverTcpError::LengthOutOfRange(frame_len));
    }
    Ok(())
}
