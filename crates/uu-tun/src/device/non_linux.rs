use std::io;

use async_trait::async_trait;

use super::{PacketDevice, TunConfig};

pub struct TunDevice;

impl TunDevice {
    pub fn create(_config: TunConfig) -> io::Result<Self> {
        Err(unsupported())
    }

    pub fn name(&self) -> io::Result<String> {
        Err(unsupported())
    }
}

#[async_trait]
impl PacketDevice for TunDevice {
    async fn recv_packet(&self, _buffer: &mut [u8]) -> io::Result<usize> {
        Err(unsupported())
    }

    async fn send_packet(&self, _packet: &[u8]) -> io::Result<usize> {
        Err(unsupported())
    }
}

fn unsupported() -> io::Error {
    io::Error::new(
        io::ErrorKind::Unsupported,
        "system TUN devices are only implemented on Linux",
    )
}
