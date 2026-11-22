use std::net::IpAddr;

use crate::config::{RawConfig, TcpChannelMode};
use crate::dual_raw_channel::DualRawTcpChannel;
use crate::error::ChannelError;
use crate::stream::XorStream;

pub struct RawChannel;

impl RawChannel {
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
