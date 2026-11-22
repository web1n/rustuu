pub mod frame;
pub mod proxy_packet;
pub mod tproxy_auth;
pub mod tproxy_fallback;
pub mod tproxy_frame;
pub mod tproxy_header;
pub mod udp_codec;
pub mod udp_over_tcp;

pub mod generated {
    include!(concat!(env!("OUT_DIR"), "/uu_proto.rs"));
}

#[cfg(test)]
mod tests {
    use prost::Message;

    use super::generated::{
        LatencyInfo, LatencyStat, MacList, MacOuiEntry, ServerPingReport, ServerPingSample,
    };

    #[test]
    fn round_trips_mac_oui_list() {
        let message = MacList {
            list_id: Some("96a92b2c-1062-4235-a448-c56829e835fe".to_string()),
            entries: vec![MacOuiEntry {
                oui: Some("BC-60-A7".to_string()),
                vendor: Some("Sony Interactive Entertainment Inc.".to_string()),
                flag: Some(0),
            }],
        };

        let decoded = MacList::decode(message.encode_to_vec().as_slice()).unwrap();

        assert_eq!(decoded.list_id, message.list_id);
        assert_eq!(decoded.entries[0].oui, Some("BC-60-A7".to_string()));
        assert_eq!(
            decoded.entries[0].vendor,
            Some("Sony Interactive Entertainment Inc.".to_string())
        );
        assert_eq!(decoded.entries[0].flag, Some(0));
    }

    #[test]
    fn round_trips_type32_quality_samples() {
        let message = LatencyStat {
            mid: Some("0000000000000039".to_string()),
            samples: vec![LatencyInfo {
                kind: Some(1),
                ip: Some(3_232_235_960),
                rtt_us: Some(38_000),
                loss: Some(0),
                extra_d: Some(0),
            }],
            router_type: Some("openwrt".to_string()),
            router_mac: Some("72:37:6f:da:a8:d9".to_string()),
        };

        let decoded = LatencyStat::decode(message.encode_to_vec().as_slice()).unwrap();

        assert_eq!(decoded.mid, Some("0000000000000039".to_string()));
        assert_eq!(decoded.samples[0].ip, Some(3_232_235_960));
        assert_eq!(decoded.samples[0].rtt_us, Some(38_000));
        assert_eq!(decoded.router_type, Some("openwrt".to_string()));
    }

    #[test]
    fn round_trips_type35_shape_without_naming_unknown_values() {
        let message = ServerPingReport {
            opaque_id: Some(vec![0x01; 36]),
            samples: vec![ServerPingSample {
                value1: Some(1),
                value2: Some(2),
                value3: Some(3),
                value4: Some(4),
            }],
            router_type: Some("openwrt".to_string()),
            router_mac: Some("72:37:6f:da:a8:d9".to_string()),
        };

        let decoded = ServerPingReport::decode(message.encode_to_vec().as_slice()).unwrap();

        assert_eq!(decoded.opaque_id.as_deref(), Some(&[0x01; 36][..]));
        assert_eq!(decoded.samples[0].value4, Some(4));
    }
}
