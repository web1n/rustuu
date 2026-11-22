use std::net::IpAddr;

use crate::config::{RawConfig, TcpChannelMode};
use crate::dual_raw_channel::DualRawTcpChannel;
use crate::error::ChannelError;
use crate::resolver::TunneledResolver;
use crate::stream::XorStream;

pub struct RawChannel;

impl RawChannel {
    pub async fn open(
        config: &RawConfig,
        target_host: &str,
        target_port: u16,
        resolver: &TunneledResolver,
    ) -> Result<XorStream, ChannelError> {
        let target_ip = resolve_target(target_host, target_port, resolver).await?;
        Self::open_resolved(config, target_ip, target_port).await
    }

    pub async fn open_resolved(
        config: &RawConfig,
        target_ip: IpAddr,
        target_port: u16,
    ) -> Result<XorStream, ChannelError> {
        match config.tcp_channel_mode {
            TcpChannelMode::LegacyRaw => {
                crate::tcp_channel::open_ip(config, target_ip, target_port).await
            }
            TcpChannelMode::DualRaw => DualRawTcpChannel::open_ip(config, target_ip, target_port)
                .await
                .map(DualRawTcpChannel::into_stream),
        }
    }

    pub(crate) async fn open_ip(
        config: &RawConfig,
        target_ip: IpAddr,
        target_port: u16,
    ) -> Result<XorStream, ChannelError> {
        Self::open_resolved(config, target_ip, target_port).await
    }
}

async fn resolve_target(
    host: &str,
    port: u16,
    resolver: &TunneledResolver,
) -> Result<IpAddr, ChannelError> {
    if let Ok(ip) = host.parse() {
        return Ok(ip);
    }
    resolver
        .resolve_host(host, port)
        .await?
        .into_iter()
        .map(|address| address.ip())
        .next()
        .ok_or(ChannelError::NoAddress)
}
