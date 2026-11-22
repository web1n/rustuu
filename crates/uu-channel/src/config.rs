use std::time::Duration;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TcpChannelMode {
    LegacyRaw,
    DualRaw,
}

#[derive(Debug, Clone)]
pub struct RawConfig {
    pub data_host: String,
    pub data_port: u16,
    pub tcp_channel_mode: TcpChannelMode,
    pub update_sni_port: Option<u16>,
    pub session_id: u64,
    pub xor_key: u8,
    pub connect_timeout: Duration,
    pub udp_over_tcp: Option<bool>,
    pub udp_header_extend_size: Option<u32>,
    pub udp_use_new_proto: Option<bool>,
}

impl RawConfig {
    pub fn udp_support_error(&self) -> Option<&'static str> {
        if self.udp_over_tcp == Some(false) {
            return Some("Acc node does not advertise UDP-over-TCP");
        }
        if self.udp_use_new_proto == Some(true) {
            return Some("Acc node selected the unimplemented UDP protocol");
        }
        if self.udp_header_extend_size.unwrap_or_default() > 0 {
            return Some("Acc node selected an unimplemented extended UDP header");
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::{RawConfig, TcpChannelMode};

    fn config() -> RawConfig {
        RawConfig {
            data_host: "127.0.0.1".to_string(),
            data_port: 1,
            tcp_channel_mode: TcpChannelMode::LegacyRaw,
            update_sni_port: None,
            session_id: 1,
            xor_key: 0,
            connect_timeout: Duration::from_secs(1),
            udp_over_tcp: None,
            udp_header_extend_size: None,
            udp_use_new_proto: None,
        }
    }

    #[test]
    fn reports_unsupported_udp_capabilities_once() {
        let mut config = config();
        assert_eq!(config.udp_support_error(), None);

        config.udp_over_tcp = Some(false);
        assert_eq!(
            config.udp_support_error(),
            Some("Acc node does not advertise UDP-over-TCP")
        );

        config.udp_over_tcp = None;
        config.udp_use_new_proto = Some(true);
        assert_eq!(
            config.udp_support_error(),
            Some("Acc node selected the unimplemented UDP protocol")
        );

        config.udp_use_new_proto = None;
        config.udp_header_extend_size = Some(1);
        assert_eq!(
            config.udp_support_error(),
            Some("Acc node selected an unimplemented extended UDP header")
        );
    }
}
