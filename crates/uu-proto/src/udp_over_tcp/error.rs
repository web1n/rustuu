use thiserror::Error;

#[derive(Debug, Error, PartialEq, Eq)]
pub enum UdpOverTcpError {
    #[error("UDP-over-TCP frame length overflow")]
    LengthOverflow,
    #[error("UDP-over-TCP frame length {0} is outside 4..=0x2000")]
    LengthOutOfRange(usize),
    #[error("UDP channel body is too short: need {needed}, got {actual}")]
    BodyTooShort { needed: usize, actual: usize },
    #[error("raw UDP channel body is missing its channel id")]
    MissingChannelId,
    #[error("invalid UDP channel extension marker 0x{0:02x}")]
    InvalidExtensionMarker(u8),
}
