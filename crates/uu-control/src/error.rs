use thiserror::Error;

#[derive(Debug, Error)]
pub enum ControlError {
    #[error("invalid router MAC address")]
    InvalidMac,
    #[error("computer hostname is empty or invalid")]
    InvalidHostname,
    #[error("invalid TLS server name")]
    InvalidServerName,
    #[error("control connection setup timed out")]
    ConnectTimeout,
    #[error("I/O failed: {0}")]
    Io(#[from] std::io::Error),
    #[error("TLS setup failed: {0}")]
    Tls(String),
    #[error("message encoding failed: {0}")]
    Encode(String),
    #[error("frame failed: {0}")]
    Frame(#[from] uu_proto::frame::FrameError),
    #[error("whoami request failed: {0}")]
    Whoami(String),
    #[error("Acc message parsing failed: {0}")]
    Acc(String),
    #[error("protobuf message decoding failed: {0}")]
    Proto(String),
    #[error("unexpected message type {actual}, expected {expected}")]
    UnexpectedMessage { expected: u32, actual: u32 },
    #[error("control connection closed")]
    Closed,
}
