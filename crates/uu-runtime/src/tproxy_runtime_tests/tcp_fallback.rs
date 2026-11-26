use super::*;
use crate::tproxy::tcp_fallback::TproxyTcpFallbackSession;
use bytes::Bytes;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use uu_proto::tproxy_auth::TPROXY_AUTH_RESPONSE_TYPE;
use uu_proto::tproxy_frame::{TproxyFrame, TproxyFrameCodec, TproxyHeaderFrameCodec};
use uu_proto::udp_codec::TproxyTcpFallbackUdpFrame;
use uu_proxy::UdpSession;

#[tokio::test]
async fn explicit_tcp_fallback_round_trips_router_inner_udp_frame() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let key_peer = Ipv4Addr::new(192, 0, 2, 10);
    let key_peer_port = 443;
    let server = tokio::spawn(async move {
        let (mut stream, _) = listener.accept().await.unwrap();
        let mut auth_codec = TproxyFrameCodec::new();
        let mut buffer = [0u8; 4096];
        loop {
            let read = stream.read(&mut buffer).await.unwrap();
            assert!(read > 0);
            if auth_codec.feed(&buffer[..read]).unwrap().pop().is_some() {
                break;
            }
        }
        let response = TproxyFrame::new(
            TPROXY_AUTH_RESPONSE_TYPE,
            0,
            serde_json::json!({
                "result": 0,
                "session_id": 11,
                "encrypt_method": 0
            })
            .to_string()
            .into_bytes(),
        )
        .encode()
        .unwrap();
        stream.write_all(&response).await.unwrap();

        let mut bridge_codec = TproxyHeaderFrameCodec::new(None);
        let bridge = loop {
            let read = stream.read(&mut buffer).await.unwrap();
            assert!(read > 0);
            if let Some(frame) = bridge_codec.feed(&buffer[..read]).unwrap().pop() {
                break frame;
            }
        };
        assert_eq!(bridge.message_type, 0x11);
        let inner_wire = bridge.encode(None).unwrap();
        let inner = TproxyTcpFallbackUdpFrame::decode(&inner_wire).unwrap();
        assert_eq!(inner.cid, 0x4321);
        assert_eq!(&inner.payload[..], b"ping");
        let response_inner = TproxyTcpFallbackUdpFrame {
            cid: inner.cid,
            peer_addr: inner.peer_addr,
            peer_port: inner.peer_port,
            payload: Bytes::from_static(b"pong"),
        }
        .encode()
        .unwrap();
        stream.write_all(&response_inner).await.unwrap();
    });

    let session = TproxyTcpFallbackSession::connect(TproxySessionConfig {
        tcp_host: "127.0.0.1".into(),
        tcp_port: address.port(),
        udp_peer: None,
        udp_local_bind: "127.0.0.1:0".parse().unwrap(),
        key_peer,
        key_peer_port,
        login: login(),
        login_packet_type: TproxyLoginPacketType::Ordinary,
        login_encryption: TproxyLoginEncryption::Plain,
        cid: 0x4321,
        bridge_field: None,
        transport: TproxyUdpTransport::TcpFallback,
        connect_timeout: Duration::from_secs(2),
    })
    .await
    .unwrap();
    let mut payload = [0u8; 64];
    let target = Endpoint {
        host: "198.51.100.9".into(),
        port: 27015,
    };
    let send = session.send_to(b"ping", 40000, &target);
    let receive = session.recv_from(&mut payload);
    let (send_result, receive_result) = tokio::join!(send, receive);
    send_result.unwrap();
    let (size, source) = receive_result.unwrap();
    assert_eq!(&payload[..size], b"pong");
    assert_eq!(source.host, "198.51.100.9");
    assert_eq!(source.port, 27015);
    server.await.unwrap();
}
