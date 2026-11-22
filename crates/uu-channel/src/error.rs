use thiserror::Error;

#[derive(Debug, Error)]
pub enum ChannelError {
    #[error("data node resolution failed: {0}")]
    Resolve(#[from] std::io::Error),
    #[error("data channel connection failed: {0}")]
    Connect(#[source] std::io::Error),
    #[error("command 8 encoding failed: {0}")]
    Encode(#[source] serde_json::Error),
    #[error("command 8 frame is too large")]
    FrameTooLarge,
    #[error("TCP channel handshake failed: {0}")]
    TcpHandshake(String),
    #[error("TCP channel command 9 read timed out during {0}")]
    TcpTimeout(&'static str),
    #[error("TCP channel response rejected with result {0}")]
    TcpRejected(i64),
    #[error("TCP channel response command was {0}, expected 9")]
    TcpUnexpectedCommand(u32),
    #[error("TCP channel frame is too large: {0} bytes")]
    TcpFrameTooLarge(usize),
    #[error("data node did not return a usable address")]
    NoAddress,
    #[error("UDP bridge handshake failed: {0}")]
    BridgeHandshake(String),
    #[error("UDP bridge framing failed: {0}")]
    BridgeProtocol(#[source] uu_proto::udp_over_tcp::UdpOverTcpError),
    #[error("UDP bridge peer closed the connection")]
    BridgeClosed,
    #[error("TPROXY frame error: {0}")]
    TproxyFrame(#[source] uu_proto::tproxy_frame::TproxyFrameError),
    #[error("TPROXY header frame error: {0}")]
    TproxyHeaderFrame(#[source] uu_proto::tproxy_frame::TproxyHeaderFrameError),
    #[error("TPROXY authentication failed: {0}")]
    TproxyAuth(#[source] uu_proto::tproxy_auth::TproxyAuthError),
    #[error("TPROXY peer closed the connection")]
    TproxyClosed,
    #[error("TPROXY bridge operation timed out: {0}")]
    TproxyTimeout(&'static str),
    #[error("TPROXY authentication rejected with result {0}")]
    TproxyRejected(i64),
    #[error("TPROXY UDP I/O failed: {0}")]
    TproxyUdpIo(#[source] std::io::Error),
    #[error("TPROXY UDP framing failed: {0}")]
    TproxyUdpProtocol(#[source] uu_proto::udp_codec::UdpCodecError),
    #[error("update-SNI port offset is outside the valid TCP port range")]
    InvalidPort,
    #[error("update-SNI header encryption failed")]
    HeaderEncryption,
    #[error("DNS resolver setup failed: {0}")]
    Resolver(String),
}
