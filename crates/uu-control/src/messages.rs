use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use prost::Message;
use uu_proto::frame::Frame;
use uu_proto::generated::{CheckBound, Connect, Device, DeviceList, Echo, Timestamp};

use crate::config::{
    ControlConfig, VirtualDevice, CLIENT_DEVICE_TYPE, UU_PLUGIN_TYPE, UU_ROUTER_INFO,
    UU_ROUTER_MODEL, UU_ROUTER_TYPE, UU_ROUTER_VERSION,
};
use crate::error::ControlError;

const UU_CHECK_BOUND_RID: &str = "0000000000000000";

#[derive(Clone, Copy, Debug, PartialEq, Eq, prost::Enumeration)]
#[repr(u32)]
pub(crate) enum MessageType {
    Echo = 0,
    EchoReply = 1,
    Connect = 2,
    ConnectReply = 3,
    DeviceList = 4,
    Acc = 6,
    AccReply = 7,
    StopAcc = 8,
    MacList = 14,
    BoundUser = 16,
    ChannelQualityReport = 32,
    ServerPing = 34,
    ServerPingReport = 35,
    CheckBound = 36,
    CheckBoundReply = 37,
    RemoteLinkConfig = 58,
}

impl MessageType {
    pub(crate) fn from_wire(value: u32) -> Option<Self> {
        Self::try_from(i32::try_from(value).ok()?).ok()
    }
}

static NEXT_MID: AtomicU64 = AtomicU64::new(1);

fn next_mid() -> String {
    format!("{:016x}", NEXT_MID.fetch_add(1, Ordering::Relaxed))
}

fn frame<T: Message>(message_type: MessageType, message: &T) -> Result<Frame, ControlError> {
    let body = message.encode_to_vec();
    Ok(Frame {
        message_type: message_type as u32,
        body: body.into(),
    })
}

pub(crate) fn timestamp() -> Timestamp {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    Timestamp {
        seconds: Some(now.as_secs()),
        microseconds: Some(u64::from(now.subsec_micros())),
    }
}

pub(crate) fn check_bound(config: &ControlConfig) -> Result<Frame, ControlError> {
    frame(
        MessageType::CheckBound,
        &CheckBound {
            rid: Some(UU_CHECK_BOUND_RID.to_string()),
            router_type: Some(UU_ROUTER_TYPE.to_string()),
            router_mac: Some(config.router_mac.clone()),
            model: Some(UU_ROUTER_MODEL.to_string()),
            version: Some(UU_ROUTER_VERSION.to_string()),
        },
    )
}

pub(crate) fn connect(
    config: &ControlConfig,
    device: &VirtualDevice,
    whoami: String,
) -> Result<Frame, ControlError> {
    frame(
        MessageType::Connect,
        &Connect {
            mid: Some(next_mid()),
            r#type: Some(UU_ROUTER_TYPE.to_string()),
            sn: Some(config.router_mac.clone()),
            version: Some(UU_ROUTER_VERSION.to_string()),
            name: Some(format!("{UU_ROUTER_TYPE}_{UU_ROUTER_MODEL}")),
            model: Some(UU_ROUTER_MODEL.to_string()),
            firmware_version_code: Some(0),
            firmware_version_name: Some(String::new()),
            ssid: Some(device.hostname.clone()),
            device_type: Some(String::new()),
            whoami: Some(whoami),
            plugin_type: Some(UU_PLUGIN_TYPE.to_string()),
            real_sn: Some(String::new()),
            firmware_type: Some(String::new()),
            router_info: Some(UU_ROUTER_INFO.to_string()),
            wan_ip: Some(0),
            wan_port_speed: Some(1000),
            debug_whoami_ip: Some(String::new()),
        },
    )
}

pub(crate) fn device_list(
    config: &ControlConfig,
    device: &VirtualDevice,
    online: bool,
) -> Result<Frame, ControlError> {
    frame(
        MessageType::DeviceList,
        &DeviceList {
            mid: Some(next_mid()),
            devices: vec![Device {
                ip: Some(device.ip),
                mac: Some(device.mac.clone()),
                hostname: Some(device.hostname.clone()),
                r#type: Some(CLIENT_DEVICE_TYPE.to_string()),
                online: Some(online),
                timestamp: Some(timestamp()),
            }],
            timestamp: Some(timestamp()),
            router_type: Some(UU_ROUTER_TYPE.to_string()),
            router_mac: Some(config.router_mac.clone()),
        },
    )
}

pub(crate) fn echo(config: &ControlConfig) -> Result<Frame, ControlError> {
    frame(
        MessageType::Echo,
        &Echo {
            mid: Some(next_mid()),
            text: Some("Hello world".to_string()),
            router_type: Some(UU_ROUTER_TYPE.to_string()),
            router_mac: Some(config.router_mac.clone()),
            timestamp: Some(timestamp()),
        },
    )
}

#[cfg(test)]
mod tests {
    use prost::Message;
    use uu_proto::generated::{CheckBound, Connect, DeviceList};

    use super::{check_bound, connect, device_list, MessageType};
    use crate::config::{ControlConfig, VirtualDevice};

    fn config() -> ControlConfig {
        ControlConfig {
            router_mac: "aa:bb:cc:dd:ee:ff".to_string(),
            router_hostname: "test-host".to_string(),
        }
    }

    #[test]
    fn check_bound_frame_contains_stable_router_identity() {
        let frame = check_bound(&config()).unwrap();
        assert_eq!(frame.message_type, MessageType::CheckBound as u32);
        let message = CheckBound::decode(frame.body.as_ref()).unwrap();
        assert_eq!(message.router_type.as_deref(), Some("h3c"));
        assert_eq!(message.router_mac.as_deref(), Some("aa:bb:cc:dd:ee:ff"));
        assert_eq!(message.model.as_deref(), Some("H3C Magic NX30 Pro"));
        assert!(message.rid.is_some());
        assert!(message.version.is_some());
    }

    #[test]
    fn connect_frame_advertises_h3c_plugin_identity() {
        let config = config();
        let device =
            VirtualDevice::from_router_mac(&config.router_mac, &config.router_hostname).unwrap();
        let frame = connect(&config, &device, "whoami".to_string()).unwrap();

        assert_eq!(frame.message_type, MessageType::Connect as u32);
        let message = Connect::decode(frame.body.as_ref()).unwrap();
        assert_eq!(message.r#type.as_deref(), Some("h3c"));
        assert_eq!(message.model.as_deref(), Some("H3C Magic NX30 Pro"));
        assert_eq!(message.plugin_type.as_deref(), Some("h3c-nx30pro"));
        assert_eq!(message.name.as_deref(), Some("h3c_H3C Magic NX30 Pro"));
    }

    #[test]
    fn device_list_frame_reflects_online_state_and_virtual_device() {
        let config = config();
        let device =
            VirtualDevice::from_router_mac(&config.router_mac, &config.router_hostname).unwrap();
        let frame = device_list(&config, &device, true).unwrap();

        assert_eq!(frame.message_type, MessageType::DeviceList as u32);
        let message = DeviceList::decode(frame.body.as_ref()).unwrap();
        assert_eq!(
            message.router_mac.as_deref(),
            Some(config.router_mac.as_str())
        );
        assert_eq!(message.router_type.as_deref(), Some("h3c"));
        let [reported] = message.devices.as_slice() else {
            panic!("expected exactly one virtual device");
        };
        assert_eq!(reported.mac.as_deref(), Some(device.mac.as_str()));
        assert_eq!(reported.ip, Some(device.ip));
        assert_eq!(reported.hostname.as_deref(), Some("test-host"));
        assert_eq!(reported.r#type.as_deref(), Some("windows"));
        assert_eq!(reported.online, Some(true));
        assert!(reported.timestamp.is_some());

        let offline =
            DeviceList::decode(device_list(&config, &device, false).unwrap().body.as_ref())
                .unwrap();
        assert_eq!(offline.devices[0].online, Some(false));
    }
}
