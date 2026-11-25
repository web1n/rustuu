use std::net::Ipv4Addr;

use hostname::get;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::error::ControlError;

pub const UU_ROUTER_TYPE: &str = "h3c";
pub const UU_ROUTER_MODEL: &str = "H3C Magic NX30 Pro";
pub const CLIENT_DEVICE_TYPE: &str = "windows";
pub(crate) const UU_ROUTER_VERSION: &str = "v14.11.2";
pub(crate) const UU_PLUGIN_TYPE: &str = "h3c-nx30pro";
pub(crate) const UU_ROUTER_INFO: &str = "rsv=0,wan_if=wan,wan_mtu=1500,path_mtu=1500";
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ControlConfig {
    pub router_mac: String,
    pub router_hostname: String,
}

impl ControlConfig {
    pub fn from_router_mac(router_mac: &str) -> Result<Self, ControlError> {
        let router_mac = normalize_mac(router_mac)?;
        let router_hostname = get()
            .map_err(ControlError::Io)?
            .to_string_lossy()
            .trim()
            .to_string();
        if router_hostname.is_empty() {
            return Err(ControlError::InvalidHostname);
        }
        Ok(Self {
            router_mac,
            router_hostname,
        })
    }
}

#[derive(Debug, Clone)]
pub struct VirtualDevice {
    pub ip: u32,
    pub mac: String,
    pub hostname: String,
}

impl VirtualDevice {
    pub fn from_router_mac(router_mac: &str, hostname: &str) -> Result<Self, ControlError> {
        let canonical = normalize_mac(router_mac)?;
        if hostname.trim().is_empty() {
            return Err(ControlError::InvalidHostname);
        }
        let digest = Sha256::digest(canonical.as_bytes());
        let mut mac = [0u8; 6];
        mac.copy_from_slice(&digest[..6]);
        mac[0] = (mac[0] & 0xfe) | 0x02;
        let mac = netip::MacAddr::from(mac).to_string();
        let address = Ipv4Addr::new(192, 168, 1, digest[6] % 254 + 1);
        Ok(Self {
            ip: u32::from(address),
            mac,
            hostname: hostname.trim().to_string(),
        })
    }
}

pub fn normalize_mac(value: &str) -> Result<String, ControlError> {
    let bytes = value.as_bytes();
    if bytes.len() != 17 || [2, 5, 8, 11, 14].iter().any(|index| bytes[*index] != b':') {
        return Err(ControlError::InvalidMac);
    }
    let address =
        netip::MacAddr::parse_ascii(value.as_bytes()).map_err(|_| ControlError::InvalidMac)?;
    Ok(address.to_string())
}

#[cfg(test)]
mod tests {
    use super::{normalize_mac, VirtualDevice};

    #[test]
    fn mac_normalization_accepts_case_changes_and_rejects_malformed_addresses() {
        assert_eq!(
            normalize_mac("AA:bB:0c:DD:eE:fF").unwrap(),
            "aa:bb:0c:dd:ee:ff"
        );
        for invalid in ["aabbccddeeff", "aa-bb-cc-dd-ee-ff", "gg:bb:cc:dd:ee:ff"] {
            assert!(normalize_mac(invalid).is_err(), "accepted {invalid}");
        }
    }

    #[test]
    fn virtual_device_identity_is_stable_and_locally_administered() {
        let first = VirtualDevice::from_router_mac("AA:BB:CC:DD:EE:FF", "  laptop  ").unwrap();
        let second = VirtualDevice::from_router_mac("aa:bb:cc:dd:ee:ff", "laptop").unwrap();

        assert_eq!(first.mac, second.mac);
        assert_eq!(first.ip, second.ip);
        assert_eq!(first.hostname, "laptop");
        let octets = first
            .mac
            .split(':')
            .map(|part| u8::from_str_radix(part, 16).unwrap())
            .collect::<Vec<_>>();
        assert_eq!(octets.len(), 6);
        assert_eq!(octets[0] & 0x03, 0x02, "MAC must be local and unicast");
        assert!((u32::from(std::net::Ipv4Addr::new(192, 168, 1, 1))
            ..=u32::from(std::net::Ipv4Addr::new(192, 168, 1, 254)))
            .contains(&first.ip));
        assert!(VirtualDevice::from_router_mac("aa:bb:cc:dd:ee:ff", "  ").is_err());
    }
}
