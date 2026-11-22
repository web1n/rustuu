mod config;
mod dns_udp;
mod dual_raw_channel;
mod error;
mod raw_channel;
mod raw_open;
mod resolver;
mod stream;
mod tcp_bridge;
mod tcp_channel;
mod tproxy_bridge;
mod tproxy_udp;
mod update_sni;

pub use config::{RawConfig, TcpChannelMode};
pub(crate) use dns_udp::TunneledDnsUdpSocket;
pub use error::ChannelError;
pub use raw_channel::RawChannel;
pub use resolver::{
    build_tunneled_resolver, build_tunneled_resolver_with_transport, TunnelDnsTransport,
    TunneledResolver,
};
pub use stream::XorStream;
pub use tcp_bridge::{UdpTcpBridge, UdpTcpBridgeReader, UdpTcpBridgeWriter};
pub use tproxy_bridge::{
    TproxyConnectOptions, TproxyLoginEncryption, TproxyTcpBridge, TproxyTcpBridgeReader,
    TproxyTcpBridgeWriter,
};
pub use tproxy_udp::TproxyUdpBridge;
