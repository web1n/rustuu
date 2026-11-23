use std::io;
use std::net::{Ipv4Addr, Ipv6Addr};

use async_trait::async_trait;
use serde::{Deserialize, Serialize};

const MAX_INTERFACE_NAME_BYTES: usize = 15;

/// A validated interface name stored as a fixed-size 15-byte field.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(transparent)]
pub struct TunInterfaceName([u8; MAX_INTERFACE_NAME_BYTES]);

impl TunInterfaceName {
    pub fn new(name: impl AsRef<str>) -> io::Result<Self> {
        let name = name.as_ref();
        let bytes = name.as_bytes();
        if bytes.is_empty() || bytes.len() > MAX_INTERFACE_NAME_BYTES {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "interface name must contain 1 to 15 bytes",
            ));
        }
        if !bytes
            .iter()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-' | b'.'))
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "interface name contains an unsupported character",
            ));
        }
        let mut fixed = [0; MAX_INTERFACE_NAME_BYTES];
        fixed[..bytes.len()].copy_from_slice(bytes);
        Ok(Self(fixed))
    }

    pub fn as_str(&self) -> &str {
        let length = self
            .0
            .iter()
            .position(|byte| *byte == 0)
            .unwrap_or(MAX_INTERFACE_NAME_BYTES);
        std::str::from_utf8(&self.0[..length]).expect("interface name is validated ASCII")
    }
}

impl<'de> Deserialize<'de> for TunInterfaceName {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let fixed = <[u8; MAX_INTERFACE_NAME_BYTES]>::deserialize(deserializer)?;
        let length = fixed
            .iter()
            .position(|byte| *byte == 0)
            .unwrap_or(MAX_INTERFACE_NAME_BYTES);
        if fixed[length..].iter().any(|byte| *byte != 0) {
            return Err(serde::de::Error::custom(
                "interface name has invalid padding",
            ));
        }
        let name = std::str::from_utf8(&fixed[..length]).map_err(serde::de::Error::custom)?;
        Self::new(name).map_err(serde::de::Error::custom)
    }
}

/// Packet-oriented I/O shared by real TUN devices and in-memory test devices.
#[async_trait]
pub trait PacketDevice: Send + Sync {
    /// Receive one complete IP packet into `buffer`.
    async fn recv_packet(&self, buffer: &mut [u8]) -> io::Result<usize>;

    /// Send one complete IP packet to the device.
    async fn send_packet(&self, packet: &[u8]) -> io::Result<usize>;
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TunConfig {
    pub name: Option<TunInterfaceName>,
    pub mtu: u16,
    pub ipv4: Option<(Ipv4Addr, u8)>,
    pub ipv6: Option<(Ipv6Addr, u8)>,
}

impl Default for TunConfig {
    fn default() -> Self {
        Self {
            name: None,
            mtu: 1500,
            ipv4: None,
            ipv6: None,
        }
    }
}

#[cfg(target_os = "linux")]
#[path = "device/linux.rs"]
mod platform;

#[cfg(not(target_os = "linux"))]
#[path = "device/non_linux.rs"]
mod platform;

pub use platform::TunDevice;

impl TunConfig {
    pub fn validate(&self) -> io::Result<()> {
        if self.mtu == 0 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "TUN MTU must be greater than zero",
            ));
        }
        if self.ipv4.is_some_and(|(_, prefix)| prefix > 32) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "IPv4 prefix length must be at most 32",
            ));
        }
        if self.ipv6.is_some_and(|(_, prefix)| prefix > 128) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "IPv6 prefix length must be at most 128",
            ));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::io;
    use std::net::{Ipv4Addr, Ipv6Addr};

    use super::{TunConfig, TunInterfaceName};

    #[test]
    fn interface_name_is_ascii_and_fits_the_fixed_kernel_field() {
        let name = TunInterfaceName::new("123456789012345").unwrap();
        assert_eq!(name.as_str(), "123456789012345");
        assert_eq!(std::mem::size_of::<TunInterfaceName>(), 15);

        for name in ["", "1234567890123456", "bad/name", "测试"] {
            assert!(TunInterfaceName::new(name).is_err());
        }
    }

    #[test]
    fn tun_config_rejects_invalid_mtu_and_prefix_lengths() {
        let error = TunConfig {
            mtu: 0,
            ..TunConfig::default()
        }
        .validate()
        .unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::InvalidInput);

        let error = TunConfig {
            ipv4: Some((Ipv4Addr::LOCALHOST, 33)),
            ..TunConfig::default()
        }
        .validate()
        .unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::InvalidInput);

        let error = TunConfig {
            ipv6: Some((Ipv6Addr::LOCALHOST, 129)),
            ..TunConfig::default()
        }
        .validate()
        .unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::InvalidInput);
    }

    #[test]
    fn tun_config_accepts_valid_prefix_lengths() {
        TunConfig {
            ipv4: Some((Ipv4Addr::LOCALHOST, 32)),
            ipv6: Some((Ipv6Addr::LOCALHOST, 128)),
            ..TunConfig::default()
        }
        .validate()
        .unwrap();
    }

    #[cfg(not(target_os = "linux"))]
    #[test]
    fn system_tun_creation_is_unimplemented() {
        let error = match super::TunDevice::create(TunConfig::default()) {
            Ok(_) => panic!("system TUN creation is Linux-only"),
            Err(error) => error,
        };
        assert_eq!(error.kind(), io::ErrorKind::Unsupported);
    }
}
