use super::diagnostics::{safe_json_detail, summarize_fields, unknown_field_candidates};
use super::wire::{encode_bytes, encode_varint_field, parse_fields, parse_tproxy_server};
use super::AccSnapshot;

#[test]
fn field_inventory_contains_shape_only() {
    let fields = parse_fields(&[0x0a, 0x01, 0xaa, 0x10, 0x96, 0x01]).unwrap();
    assert_eq!(summarize_fields(&fields), vec![(1, 2, 1, 1), (2, 0, 1, 2)]);
}

#[test]
fn json_detail_keeps_udp_speed_test_values() {
    let value = br#"{"speed_test":[{"type":"udp","ports":[9999,9998]}]}"#;
    assert_eq!(
        safe_json_detail(57, value).as_deref(),
        Some("field57=speed_test=[{type=udp,ports=[9999,9998]}]")
    );
}

#[test]
fn json_detail_keeps_tproxy_switches_without_whitelist_values() {
    let value = br#"{
            "localproxy_enable_dual_stack": true,
            "localproxy_use_pure_grp": false,
            "tun2proxy_use_pure_grp": true,
            "multi_src_port": 1,
            "tcp_whitelist": ["redacted.example"],
            "udp_whitelist": []
        }"#;
    assert_eq!(
            safe_json_detail(29, value).as_deref(),
            Some("field29=flags=[localproxy_enable_dual_stack=true,localproxy_use_pure_grp=false,tun2proxy_use_pure_grp=true],multi_src_port=1,tcp_whitelist_len=1,udp_whitelist_len=0")
        );
}

#[test]
fn parses_acc_server_tproxy_endpoint_fields() {
    let mut value = Vec::new();
    encode_varint_field(&mut value, 2, u32::from_be_bytes([36, 49, 31, 19]).into());
    encode_varint_field(&mut value, 3, 8003);
    encode_varint_field(&mut value, 4, u32::from_be_bytes([36, 49, 31, 19]).into());
    encode_varint_field(&mut value, 6, 1);
    encode_bytes(&mut value, 7, "长春电信840".as_bytes());
    encode_varint_field(&mut value, 8, 1);
    encode_varint_field(&mut value, 15, 1084);
    encode_bytes(&mut value, 16, b"tproxy-node");
    encode_varint_field(&mut value, 20, 8443);
    encode_varint_field(&mut value, 23, 8444);

    let server = parse_tproxy_server(&value).unwrap();
    assert_eq!(
        server.host,
        "36.49.31.19".parse::<std::net::Ipv4Addr>().unwrap()
    );
    assert_eq!(server.port, 8003);
    assert_eq!(
        server.ping_server,
        Some("36.49.31.19".parse::<std::net::Ipv4Addr>().unwrap())
    );
    assert_eq!(server.mode, Some(1));
    assert_eq!(server.online, Some(true));
    assert_eq!(server.netask_port, Some(1084));
    assert_eq!(server.tls_port, Some(8443));
    assert_eq!(server.quic_port, Some(8444));
    assert_eq!(server.server_id.as_deref(), Some("tproxy-node"));
}

#[test]
fn parses_router_update_sni_absolute_port() {
    let mut value = Vec::new();
    encode_varint_field(&mut value, 23, 5556);

    let snapshot = AccSnapshot::parse(&value).expect("minimal Acc response should parse");
    assert_eq!(snapshot.update_sni_port, Some(5556));
}

#[test]
fn unknown_field_candidates_reports_hybrid_json_keys_without_values() {
    let mut value = Vec::new();
    encode_bytes(
        &mut value,
        99,
        br#"{"local_tcp_real_ips":"redacted","has_sni_proto_header":true}"#,
    );
    let fields = parse_fields(&value).unwrap();
    let candidates = unknown_field_candidates(&fields);
    assert_eq!(candidates.len(), 1);
    assert!(candidates[0].contains("local_tcp_real_ips"));
    assert!(candidates[0].contains("has_sni_proto_header"));
    assert!(!candidates[0].contains("redacted"));
}

#[test]
fn unknown_field_candidates_walks_nested_protobuf_shapes() {
    let mut nested = Vec::new();
    encode_bytes(&mut nested, 2, b"local_tcp_real_ips");
    let mut value = Vec::new();
    encode_bytes(&mut value, 98, &nested);
    let fields = parse_fields(&value).unwrap();
    let candidates = unknown_field_candidates(&fields);
    assert!(candidates.iter().any(|entry| entry.contains("field98")));
    assert!(candidates.iter().any(|entry| entry.contains("printable")));
}

#[test]
fn field_parser_rejects_truncated_values_and_unsupported_wire_types() {
    for malformed in [
        &[0x80][..],             // unfinished key varint
        &[0x0a, 0x02, 0x01][..], // length-delimited value is short
        &[0x09, 0, 0, 0, 0][..], // fixed64 value is short
        &[0x0d, 0, 0, 0][..],    // fixed32 value is short
        &[0x0b][..],             // protobuf groups are unsupported
    ] {
        assert!(parse_fields(malformed).is_err(), "accepted {malformed:?}");
    }
    assert!(
        parse_fields(&[0x80; 10]).is_err(),
        "accepted an unterminated 10-byte varint"
    );
}

#[test]
fn acc_reply_updates_device_online_once_and_preserves_other_fields() {
    let mut device = Vec::new();
    encode_bytes(&mut device, 1, b"device-name");
    encode_varint_field(&mut device, 5, 1);
    encode_bytes(&mut device, 9, b"preserved");

    let mut request = Vec::new();
    encode_bytes(&mut request, 1, b"reply-mid");
    encode_bytes(&mut request, 2, &device);
    let snapshot = AccSnapshot::parse(&request).unwrap();

    for (result, expected_online) in [(0, 1), (1, 0)] {
        let reply = snapshot.reply_body(result);
        let fields = parse_fields(&reply).unwrap();
        assert_eq!(
            super::wire::first_bytes(&fields, 1).as_deref(),
            Some(b"reply-mid".as_slice())
        );
        assert_eq!(super::wire::first_varint(&fields, 3), Some(result.into()));

        let device = super::wire::first_bytes(&fields, 2).unwrap();
        let device_fields = parse_fields(&device).unwrap();
        assert_eq!(
            device_fields
                .iter()
                .filter(|field| field.number == 5)
                .count(),
            1,
            "the old online field must be replaced, not duplicated"
        );
        assert_eq!(
            super::wire::first_varint(&device_fields, 5),
            Some(expected_online)
        );
        assert_eq!(
            super::wire::first_bytes(&device_fields, 9).as_deref(),
            Some(b"preserved".as_slice())
        );
    }
}

#[test]
fn acc_login_uses_control_port_when_present_and_data_port_fallback_otherwise() {
    fn snapshot(control_port: Option<u64>) -> AccSnapshot {
        let mut server = Vec::new();
        encode_varint_field(&mut server, 2, u32::from_be_bytes([192, 0, 2, 7]).into());
        encode_varint_field(&mut server, 3, 10023);
        if let Some(port) = control_port {
            encode_varint_field(&mut server, 20, port);
        }
        encode_bytes(&mut server, 16, b"node-id");

        let mut response = Vec::new();
        encode_bytes(&mut response, 3, b"user");
        encode_bytes(&mut response, 4, b"password");
        encode_bytes(&mut response, 5, &server);
        encode_bytes(&mut response, 9, b"game-id");
        AccSnapshot::parse(&response).unwrap()
    }

    let explicit = snapshot(Some(12001)).login_for_server(0).unwrap();
    assert_eq!(
        explicit.host,
        "192.0.2.7".parse::<std::net::Ipv4Addr>().unwrap()
    );
    assert_eq!(explicit.control_port, 12001);
    assert_eq!(explicit.server_id, "node-id");

    let fallback = snapshot(None).login_for_server(0).unwrap();
    assert_eq!(fallback.control_port, 10123);
    assert!(snapshot(None).login_for_server(1).is_err());
}

#[test]
fn tproxy_login_uses_the_shared_account_credentials() {
    let mut server = Vec::new();
    encode_varint_field(&mut server, 2, u32::from_be_bytes([192, 0, 2, 19]).into());
    encode_varint_field(&mut server, 3, 8003);
    encode_bytes(&mut server, 16, b"tproxy-node");

    let mut response = Vec::new();
    encode_bytes(&mut response, 3, b"user");
    encode_bytes(&mut response, 4, b"password");
    encode_bytes(&mut response, 9, b"game-id");
    encode_bytes(&mut response, 30, &server);
    let snapshot = AccSnapshot::parse(&response).unwrap();

    let login = snapshot.tproxy_login_for_server(0).unwrap();
    assert_eq!(
        login.host,
        "192.0.2.19".parse::<std::net::Ipv4Addr>().unwrap()
    );
    assert_eq!(login.port, 8003);
    assert_eq!(login.username, "user");
    assert_eq!(login.password, "password");
    assert_eq!(login.game_id, "game-id");
    assert_eq!(login.server_id, "tproxy-node");
}
