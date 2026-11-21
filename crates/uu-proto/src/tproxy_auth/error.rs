use thiserror::Error;

use crate::tproxy_frame::TproxyFrameError;

#[derive(Debug, Error)]
pub enum TproxyAuthError {
    #[error("TPROXY frame error: {0}")]
    Frame(#[from] TproxyFrameError),
    #[error("TPROXY authentication JSON error: {0}")]
    Json(#[from] serde_json::Error),
    #[error("TPROXY authentication JSON must be an object")]
    JsonObjectRequired,
    #[error("TPROXY authentication JSON field {0} is missing or has an invalid type")]
    InvalidField(&'static str),
    #[error("TPROXY login JSON is too large: {0} bytes")]
    JsonPayloadTooLarge(usize),
    #[error("TPROXY frame is truncated: need at least {needed} bytes, got {actual}")]
    Truncated { needed: usize, actual: usize },
    #[error("TPROXY frame has trailing bytes: frame is {frame_len} bytes, got {actual}")]
    TrailingBytes { frame_len: usize, actual: usize },
    #[error("unexpected TPROXY packet type 0x{actual:02x}; expected 0x{expected:02x}")]
    UnexpectedPacketType { expected: u8, actual: u8 },
    #[error("TPROXY authentication encryption method {0} is not implemented")]
    UnsupportedEncryptionMethod(u8),
    #[error("TPROXY post-authentication encryption method {0} is not supported")]
    UnsupportedEncryptionName(String),
    #[error("TPROXY XOR negotiation did not include encrypt_key")]
    MissingXorKey,
    #[error("TPROXY AES-GCM response requires an encryption key")]
    MissingEncryptionKey,
    #[error("TPROXY AES-GCM error: {0}")]
    Crypto(#[from] uu_crypto::tproxy_gcm::TproxyGcmError),
}
