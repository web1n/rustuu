use super::*;
use std::net::Ipv4Addr;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use uu_crypto::tproxy_gcm;
use uu_proto::tproxy_auth::TPROXY_AUTH_RESPONSE_TYPE;
use uu_proto::tproxy_frame::{TproxyFrame, TproxyFrameCodec, TproxyHeaderFrame};

fn login() -> TproxyLogin {
    TproxyLogin {
        username: "probe-user".to_owned(),
        password: "probe-password".to_owned(),
        game_id: "probe-game".to_owned(),
        is_p2p_game: 0,
        encrypt_on: 1,
        support_kcp: 0,
        support_pure_grp: 0,
        server_id: "probe-server".to_owned(),
        target_addr: None,
        support_channel_quality_report: 0,
        support_grp_conv: 0,
    }
}

async fn server_with_plain_response(
    value: serde_json::Value,
) -> (u16, tokio::task::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let response = TproxyFrame::new(
        TPROXY_AUTH_RESPONSE_TYPE,
        0,
        serde_json::to_vec(&value).unwrap(),
    )
    .encode()
    .unwrap();
    let server = tokio::spawn(async move {
        let (mut stream, _) = listener.accept().await.unwrap();
        let mut request = [0u8; 4096];
        assert!(stream.read(&mut request).await.unwrap() > 0);
        stream.write_all(&response).await.unwrap();
    });
    (port, server)
}

#[tokio::test]
async fn authenticates_and_preserves_raw_post_auth_headers() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let key_peer = Ipv4Addr::new(192, 0, 2, 10);
    let key_peer_port = 443;

    let server = tokio::spawn(async move {
        let (mut stream, _) = listener.accept().await.unwrap();
        let key = tproxy::derive_key(key_peer, key_peer_port);
        let mut codec = TproxyFrameCodec::new();
        let mut buffer = [0u8; 4096];
        let login_frame = loop {
            let read = stream.read(&mut buffer).await.unwrap();
            assert!(read > 0);
            if let Some(frame) = codec.feed(&buffer[..read]).unwrap().into_iter().next() {
                break frame;
            }
        };
        assert_eq!(login_frame.packet_type, 0x12);
        assert_eq!(login_frame.encrypt_method, 2);
        let login_json = tproxy_gcm::decrypt(&login_frame.body, &key).unwrap();
        let login_value: serde_json::Value = serde_json::from_slice(&login_json).unwrap();
        assert_eq!(login_value["platform"], "router");
        assert_eq!(login_value["game_id"], "probe-game");

        let response = serde_json::json!({
            "result": 0,
            "session_id": 7,
            "encrypt_method": "XOR",
            "encrypt_key": "Z"
        });
        let response = TproxyFrame::new(
            TPROXY_AUTH_RESPONSE_TYPE,
            0,
            serde_json::to_vec(&response).unwrap(),
        )
        .encode()
        .unwrap();
        let business = TproxyHeaderFrame::new(0x21, b"server-body".to_vec())
            .encode(Some(b'Z'))
            .unwrap();
        let mut combined = response.to_vec();
        combined.extend_from_slice(&business);
        stream.write_all(&combined).await.unwrap();

        let mut header = [0u8; 3];
        stream.read_exact(&mut header).await.unwrap();
        let body_len = u16::from_be_bytes([header[1], header[2]]) as usize;
        let mut wire = header.to_vec();
        let mut body = vec![0u8; body_len];
        stream.read_exact(&mut body).await.unwrap();
        wire.extend_from_slice(&body);
        let frame = TproxyHeaderFrame::decode(&wire, Some(b'Z')).unwrap();
        assert_eq!(frame.message_type, 0x20);
        assert_eq!(&frame.body[..], b"probe-body");
    });

    let bridge = TproxyTcpBridge::connect(
        "127.0.0.1",
        address.port(),
        key_peer,
        key_peer_port,
        &login(),
        TproxyLoginPacketType::Ordinary,
        Duration::from_secs(2),
    )
    .await
    .unwrap();
    assert_eq!(bridge.auth().result, 0);
    assert_eq!(bridge.auth().session_id, Some(7));
    assert_eq!(bridge.auth().xor_key(), Some(b'Z'));
    let (mut reader, mut writer) = bridge.into_split();
    let mut buffer = [0u8; 1024];
    let pending = reader.recv_tproxy_headers(&mut buffer).await.unwrap();
    assert_eq!(pending.len(), 1);
    assert_eq!(pending[0].message_type, 0x21);
    assert_eq!(&pending[0].body[..], b"server-body");
    writer
        .send_tproxy_header(
            &TproxyHeaderFrame::new(0x20, b"probe-body".to_vec())
                .encode(None)
                .unwrap(),
        )
        .await
        .unwrap();
    server.await.unwrap();
}

#[tokio::test]
async fn returns_server_rejection_before_validating_post_auth_encryption() {
    let (port, server) = server_with_plain_response(serde_json::json!({ "result": -7 })).await;
    assert!(matches!(
        TproxyTcpBridge::connect(
            "127.0.0.1",
            port,
            Ipv4Addr::new(192, 0, 2, 10),
            443,
            &login(),
            TproxyLoginPacketType::Ordinary,
            Duration::from_secs(1),
        )
        .await,
        Err(ChannelError::TproxyRejected(-7))
    ));
    server.await.unwrap();
}

#[tokio::test]
async fn rejects_success_response_with_xor_method_but_no_key() {
    let (port, server) = server_with_plain_response(serde_json::json!({
        "result": 0,
        "encrypt_method": "XOR"
    }))
    .await;

    assert!(matches!(
        TproxyTcpBridge::connect(
            "127.0.0.1",
            port,
            Ipv4Addr::new(192, 0, 2, 10),
            443,
            &login(),
            TproxyLoginPacketType::Ordinary,
            Duration::from_secs(1),
        )
        .await,
        Err(ChannelError::TproxyAuth(
            uu_proto::tproxy_auth::TproxyAuthError::MissingXorKey
        ))
    ));
    server.await.unwrap();
}

#[tokio::test]
async fn auth_timeout_closes_the_cancelled_connect_stream() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let server = tokio::spawn(async move {
        let (mut stream, _) = listener.accept().await.unwrap();
        let mut buffer = [0u8; 256];
        loop {
            if stream.read(&mut buffer).await.unwrap() == 0 {
                break;
            }
        }
    });

    assert!(matches!(
        TproxyTcpBridge::connect(
            "127.0.0.1",
            port,
            Ipv4Addr::new(192, 0, 2, 10),
            443,
            &login(),
            TproxyLoginPacketType::Ordinary,
            Duration::from_millis(250),
        )
        .await,
        Err(ChannelError::TproxyTimeout("authentication response read"))
    ));
    tokio::time::timeout(Duration::from_secs(1), server)
        .await
        .unwrap()
        .unwrap();
}
