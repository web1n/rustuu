use thiserror::Error;

#[derive(Debug, Error)]
pub enum MainlinkError {
    #[error("mainlink connection failed: {0}")]
    Io(#[from] std::io::Error),
    #[error("mainlink TLS setup failed: {0}")]
    Tls(String),
    #[error("invalid mainlink TLS server name")]
    InvalidServerName,
    #[error("system random source failed while building mainlink prefix")]
    Random,
    #[error("mainlink login JSON encoding failed: {0}")]
    Encode(#[source] serde_json::Error),
    #[error("mainlink frame is too large: declared {0} bytes")]
    FrameTooLarge(usize),
    #[error("mainlink frame is truncated")]
    Truncated,
    #[error("mainlink packet decode failed: {0}")]
    Packet(#[from] uu_proto::proxy_packet::ProxyPacketError),
    #[error("mainlink RC2 operation failed: {0}")]
    Crypto(String),
    #[error("mainlink response JSON failed: {0}")]
    Response(String),
}
