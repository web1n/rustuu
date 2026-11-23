use async_trait::async_trait;
use std::io;
use tun_rs::{AsyncDevice, DeviceBuilder};

use super::{PacketDevice, TunConfig};

/// Linux TUN adapter. Route installation remains the caller's responsibility.
pub struct TunDevice {
    inner: AsyncDevice,
}

impl TunDevice {
    pub fn create(config: TunConfig) -> io::Result<Self> {
        config.validate()?;

        let mut builder = DeviceBuilder::new().mtu(config.mtu);
        if let Some(name) = config.name {
            builder = builder.name(name.as_str().to_owned());
        }
        if let Some((address, prefix)) = config.ipv4 {
            builder = builder.ipv4(address, prefix, None);
        }
        if let Some((address, prefix)) = config.ipv6 {
            builder = builder.ipv6(address, prefix);
        }

        builder = builder.with(|options| {
            options.packet_information(false);
        });

        Ok(Self {
            inner: builder.build_async()?,
        })
    }

    pub fn name(&self) -> io::Result<String> {
        self.inner.name()
    }
}

#[async_trait]
impl PacketDevice for TunDevice {
    async fn recv_packet(&self, buffer: &mut [u8]) -> io::Result<usize> {
        self.inner.recv(buffer).await
    }

    async fn send_packet(&self, packet: &[u8]) -> io::Result<usize> {
        self.inner.send(packet).await
    }
}
