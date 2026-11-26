//! Runtime transports built on the confirmed TPROXY wire formats.

#[cfg(test)]
pub(crate) mod tcp_fallback;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::time::Duration;

use uu_channel::{TproxyConnectOptions, TproxyLoginEncryption, TproxyTcpBridge};
use uu_proto::tproxy_auth::{TproxyLogin, TproxyLoginPacketType};
use uu_proxy::{Endpoint, ProxyError};

static QUALITY_CLOCK_START: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();

mod native_udp;

pub use native_udp::TproxyUdpSession;

/// All values needed to open one explicit TPROXY UDP association.
#[derive(Debug, Clone)]
pub struct TproxySessionConfig {
    pub tcp_host: String,
    pub tcp_port: u16,
    pub udp_peer: Option<SocketAddr>,
    pub udp_local_bind: SocketAddr,
    pub key_peer: Ipv4Addr,
    pub key_peer_port: u16,
    pub login: TproxyLogin,
    pub login_packet_type: TproxyLoginPacketType,
    pub login_encryption: TproxyLoginEncryption,
    pub cid: u32,
    /// Native UDP `field2`. When omitted, [`TproxyUdpSession`] uses the
    /// authenticated `session_id` returned by the server, matching the
    /// router binary. Set this only when a caller is deliberately replaying a
    /// captured/native test association.
    pub bridge_field: Option<u32>,
    pub transport: TproxyUdpTransport,
    pub connect_timeout: Duration,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TproxyUdpTransport {
    NativeUdp,
    #[cfg(test)]
    TcpFallback,
}

pub(crate) async fn connect_authenticated(
    config: &TproxySessionConfig,
) -> Result<TproxyTcpBridge, ProxyError> {
    TproxyTcpBridge::connect_with_login_encryption(TproxyConnectOptions {
        host: &config.tcp_host,
        port: config.tcp_port,
        key_peer: config.key_peer,
        key_peer_port: config.key_peer_port,
        login: &config.login,
        packet_type: config.login_packet_type,
        login_encryption: config.login_encryption,
        connect_timeout: config.connect_timeout,
    })
    .await
    .map_err(upstream)
}

pub(crate) async fn target_ipv4(target: &Endpoint) -> Result<Ipv4Addr, ProxyError> {
    if let Ok(ip) = target.host.parse::<IpAddr>() {
        return match ip {
            IpAddr::V4(ip) => Ok(ip),
            IpAddr::V6(_) => Err(ProxyError::Unsupported(
                "TPROXY UDP session currently supports IPv4 targets only".into(),
            )),
        };
    }
    let addresses = uu_net::resolve_host(&target.host, target.port)
        .await
        .map_err(ProxyError::Io)?;
    addresses
        .into_iter()
        .find_map(|address| match address.ip() {
            IpAddr::V4(ip) => Some(ip),
            IpAddr::V6(_) => None,
        })
        .ok_or_else(|| ProxyError::Unsupported("TPROXY UDP target has no IPv4 address".into()))
}

pub(crate) fn upstream(error: impl std::error::Error + Send + Sync + 'static) -> ProxyError {
    ProxyError::Upstream(Box::new(error))
}

/// Return a process-local monotonic millisecond timestamp.
/// Only the low 16 bits are serialized by `TproxyUdpMcWithTsCodec`.
pub(super) fn quality_timestamp_millis() -> u16 {
    QUALITY_CLOCK_START
        .get_or_init(std::time::Instant::now)
        .elapsed()
        .as_millis() as u16
}

#[cfg(test)]
#[path = "../tproxy_runtime_tests/mod.rs"]
mod tests;
