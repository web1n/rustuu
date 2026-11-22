use super::*;
use serde_json::Value;

fn login() -> TproxyLogin {
    TproxyLogin {
        username: "user\"name".to_owned(),
        password: "pass\\word".to_owned(),
        game_id: "game".to_owned(),
        is_p2p_game: 0,
        encrypt_on: 1,
        support_kcp: 0,
        support_pure_grp: 0,
        server_id: "server".to_owned(),
        target_addr: None,
        support_channel_quality_report: 1,
        support_grp_conv: 0,
    }
}

#[test]
fn login_json_keeps_confirmed_field_order_and_escaping() {
    let json = login().encode_json().unwrap();
    let text = std::str::from_utf8(&json).unwrap();
    assert_eq!(
        text,
        r#"{"username":"user\"name","password":"pass\\word","game_id":"game","is_p2p_game":0,"encrypt_on":1,"platform":"router","support_kcp":0,"support_pure_grp":0,"server_id":"server","support_channel_quality_report":1,"support_grp_conv":0}"#
    );
}

#[test]
fn target_login_adds_target_address_and_uses_type_zero() {
    let mut login = login();
    login.target_addr = Some("198.51.100.9:443".to_owned());
    let encoded_json = login.encode_json().unwrap();
    let json = std::str::from_utf8(&encoded_json).unwrap();
    assert_eq!(
        json,
        r#"{"username":"user\"name","password":"pass\\word","game_id":"game","is_p2p_game":0,"encrypt_on":1,"platform":"router","target_addr":"198.51.100.9:443","support_kcp":0,"support_pure_grp":0,"server_id":"server","support_channel_quality_report":1,"support_grp_conv":0}"#
    );
    let frame = login.encode_frame(TproxyLoginPacketType::Target).unwrap();
    assert_eq!(frame[0], 0);
}

#[test]
fn login_json_accepts_the_exact_size_limit_and_rejects_one_byte_over() {
    let mut login = login();
    login.password.clear();
    let base_len = login.encode_json().unwrap().len();
    login.password = "x".repeat(TPROXY_LOGIN_JSON_MAX_LEN - base_len);
    assert_eq!(
        login.encode_json().unwrap().len(),
        TPROXY_LOGIN_JSON_MAX_LEN
    );

    login.password.push('x');
    assert!(matches!(
        login.encode_json(),
        Err(TproxyAuthError::JsonPayloadTooLarge(length))
            if length == TPROXY_LOGIN_JSON_MAX_LEN + 1
    ));
}

#[test]
fn login_frame_header_keeps_both_confirmed_packet_types() {
    let ordinary = login()
        .encode_frame(TproxyLoginPacketType::Ordinary)
        .unwrap();
    let target = login().encode_frame(TproxyLoginPacketType::Target).unwrap();
    for (frame, packet_type) in [
        (ordinary, TPROXY_LOGIN_TYPE),
        (target, TPROXY_TARGET_LOGIN_TYPE),
    ] {
        assert_eq!(frame[0], packet_type);
        assert_eq!(
            u16::from_be_bytes([frame[1], frame[2]]) as usize,
            frame.len() - 3
        );
        assert_eq!(frame[3], TPROXY_ENCRYPT_PLAIN);
    }
}

#[test]
fn decodes_gcm_auth_response_and_xor_key() {
    let key = [0x21; 16];
    let payload = serde_json::json!({
        "result": 0,
        "session_id": 42,
        "support_kcp": 1,
        "support_pure_grp": false,
        "support_grp_conv": 0,
        "support_channel_quality_report": true,
        "encrypt_method": "XOR",
        "encrypt_key": "Z"
    });
    let plaintext = serde_json::to_vec(&payload).unwrap();
    let encrypted = uu_crypto::tproxy_gcm::encrypt(&plaintext, &key);
    let frame = encode_frame(TPROXY_AUTH_RESPONSE_TYPE, TPROXY_ENCRYPT_AES_GCM, encrypted).unwrap();

    let response = decode_auth_response_with_key(&frame, Some(&key)).unwrap();
    assert_eq!(response.result, 0);
    assert_eq!(response.session_id, Some(42));
    assert_eq!(response.support_kcp, Some(true));
    assert_eq!(response.support_pure_grp, Some(false));
    assert_eq!(response.xor_key(), Some(b'Z'));
}

#[test]
fn rejects_gcm_response_without_a_key() {
    let frame = encode_frame(
        TPROXY_AUTH_RESPONSE_TYPE,
        TPROXY_ENCRYPT_AES_GCM,
        vec![16; 33],
    )
    .unwrap();
    assert!(matches!(
        decode_auth_response(&frame),
        Err(TproxyAuthError::MissingEncryptionKey)
    ));
}

#[test]
fn rejects_malformed_xor_negotiation_instead_of_using_zero() {
    let response = TproxyAuthResponse {
        result: 0,
        session_id: None,
        support_kcp: None,
        support_pure_grp: None,
        support_grp_conv: None,
        support_channel_quality_report: None,
        encrypt_method: Some(Value::String("XOR".to_owned())),
        encrypt_key: None,
    };
    assert_eq!(response.xor_key(), None);
    assert!(matches!(
        response.checked_xor_key(),
        Err(TproxyAuthError::MissingXorKey)
    ));
}

#[test]
fn checked_xor_key_accepts_only_confirmed_plain_and_xor_forms() {
    for payload in [
        br#"{"result":0}"#.as_slice(),
        br#"{"result":0,"encrypt_method":0}"#,
    ] {
        assert_eq!(
            parse_auth_response(payload)
                .unwrap()
                .checked_xor_key()
                .unwrap(),
            0
        );
    }

    assert!(matches!(
        parse_auth_response(br#"{"result":0,"encrypt_method":"AES"}"#)
            .unwrap()
            .checked_xor_key(),
        Err(TproxyAuthError::UnsupportedEncryptionName(name)) if name == "AES"
    ));
    assert!(matches!(
        parse_auth_response(br#"{"result":0,"encrypt_method":2}"#)
            .unwrap()
            .checked_xor_key(),
        Err(TproxyAuthError::InvalidField("encrypt_method"))
    ));
}

#[test]
fn authentication_parser_rejects_invalid_objects_and_fields() {
    assert!(matches!(
        parse_auth_response(b"[]"),
        Err(TproxyAuthError::JsonObjectRequired)
    ));
    assert!(matches!(
        parse_auth_response(br#"{"session_id":1}"#),
        Err(TproxyAuthError::InvalidField("result"))
    ));
    assert!(matches!(
        parse_auth_response(br#"{"result":0,"session_id":4294967296}"#),
        Err(TproxyAuthError::InvalidField("session_id"))
    ));
    assert!(matches!(
        parse_auth_response(br#"{"result":0,"support_kcp":"yes"}"#),
        Err(TproxyAuthError::InvalidField("support_kcp"))
    ));
    assert!(matches!(
        parse_auth_response(br#"{"result":0,"encrypt_key":42}"#),
        Err(TproxyAuthError::InvalidField("encrypt_key"))
    ));
}

#[test]
fn auth_decoder_rejects_unexpected_type_unsupported_method_and_trailing_bytes() {
    let response = br#"{"result":0}"#;
    let wrong_type = encode_frame(0x20, TPROXY_ENCRYPT_PLAIN, &response[..]).unwrap();
    assert!(matches!(
        decode_auth_response(&wrong_type),
        Err(TproxyAuthError::UnexpectedPacketType {
            expected: TPROXY_AUTH_RESPONSE_TYPE,
            actual: 0x20,
        })
    ));

    let unsupported = encode_frame(TPROXY_AUTH_RESPONSE_TYPE, 1, &response[..]).unwrap();
    assert!(matches!(
        decode_auth_response(&unsupported),
        Err(TproxyAuthError::UnsupportedEncryptionMethod(1))
    ));

    let mut trailing = encode_frame(
        TPROXY_AUTH_RESPONSE_TYPE,
        TPROXY_ENCRYPT_PLAIN,
        &response[..],
    )
    .unwrap()
    .to_vec();
    trailing.push(0);
    assert!(matches!(
        decode_auth_response(&trailing),
        Err(TproxyAuthError::TrailingBytes { .. })
    ));
}
