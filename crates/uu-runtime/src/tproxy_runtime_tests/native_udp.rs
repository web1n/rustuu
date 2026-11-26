use super::*;
use bytes::Bytes;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, UdpSocket};
use uu_proto::tproxy_auth::TPROXY_AUTH_RESPONSE_TYPE;
use uu_proto::tproxy_frame::{TproxyFrame, TproxyFrameCodec};
use uu_proto::udp_codec::TproxyUdpPacket;
use uu_proxy::UdpSession;

#[tokio::test]
async fn negotiated_quality_capability_uses_timestamp_header() {
    let tcp_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let tcp_address = tcp_listener.local_addr().unwrap();
    let udp_server = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let udp_address = udp_server.local_addr().unwrap();
    let key_peer = Ipv4Addr::new(192, 0, 2, 10);

    let server = tokio::spawn(async move {
        let (mut stream, _) = tcp_listener.accept().await.unwrap();
        let mut codec = TproxyFrameCodec::new();
        let mut buffer = [0u8; 4096];
        loop {
            let read = stream.read(&mut buffer).await.unwrap();
            assert!(read > 0);
            if codec.feed(&buffer[..read]).unwrap().pop().is_some() {
                break;
            }
        }
        let response = TproxyFrame::new(
            TPROXY_AUTH_RESPONSE_TYPE,
            0,
            serde_json::json!({
                "result": 0,
                "session_id": 9,
                "support_channel_quality_report": 1,
                "encrypt_method": 0
            })
            .to_string()
            .into_bytes(),
        )
        .encode()
        .unwrap();
        stream.write_all(&response).await.unwrap();

        let mut wire = [0u8; 2048];
        let (read, source) = udp_server.recv_from(&mut wire).await.unwrap();
        assert_eq!(&wire[..2], &[0, 0x19]);
        let packet = TproxyUdpPacket::decode(&wire[..read]).unwrap();
        assert!(packet.timestamp.is_some());
        let response = TproxyUdpPacket {
            field2: packet.field2,
            field6: packet.field6,
            field11: packet.field11,
            field15: packet.field15,
            sequence: packet.sequence,
            timestamp: packet.timestamp,
            payload: Bytes::from_static(b"pong"),
        }
        .encode()
        .unwrap();
        udp_server.send_to(&response, source).await.unwrap();
    });

    let session = TproxyUdpSession::connect(TproxySessionConfig {
        tcp_host: "127.0.0.1".into(),
        tcp_port: tcp_address.port(),
        udp_peer: Some(udp_address),
        udp_local_bind: "127.0.0.1:0".parse().unwrap(),
        key_peer,
        key_peer_port: 443,
        login: login(),
        login_packet_type: TproxyLoginPacketType::Ordinary,
        login_encryption: TproxyLoginEncryption::Plain,
        cid: 0x1234,
        bridge_field: None,
        transport: TproxyUdpTransport::NativeUdp,
        connect_timeout: Duration::from_secs(2),
    })
    .await
    .unwrap();
    let target = Endpoint {
        host: "198.51.100.9".into(),
        port: 27015,
    };
    let mut payload = [0u8; 64];
    let (send_result, receive_result) = tokio::join!(
        session.send_to(b"ping", 40000, &target),
        session.recv_from(&mut payload)
    );
    send_result.unwrap();
    let (size, _) = receive_result.unwrap();
    assert_eq!(&payload[..size], b"pong");
    server.await.unwrap();
}

#[tokio::test]
async fn explicit_session_authenticates_and_round_trips_native_udp() {
    let tcp_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let tcp_address = tcp_listener.local_addr().unwrap();
    let udp_server = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let udp_address = udp_server.local_addr().unwrap();
    let key_peer = Ipv4Addr::new(192, 0, 2, 10);
    let key_peer_port = 443;

    let server = tokio::spawn(async move {
        let (mut stream, _) = tcp_listener.accept().await.unwrap();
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
        assert_eq!(login_frame.encrypt_method, 0);
        let response = TproxyFrame::new(
            TPROXY_AUTH_RESPONSE_TYPE,
            0,
            serde_json::json!({
                "result": 0,
                "session_id": 9,
                "encrypt_method": 0
            })
            .to_string()
            .into_bytes(),
        )
        .encode()
        .unwrap();
        stream.write_all(&response).await.unwrap();

        let mut wire = [0u8; 2048];
        let (read, source) = udp_server.recv_from(&mut wire).await.unwrap();
        let packet = TproxyUdpPacket::decode(&wire[..read]).unwrap();
        assert_eq!(packet.field2, 9);
        assert_eq!(packet.field6, 0x1234);
        assert_eq!(packet.field11, [198, 51, 100, 9]);
        assert_eq!(packet.field15, 27015u16.to_be_bytes());
        assert_eq!(&packet.payload[..], b"ping");
        let wrong_bridge = TproxyUdpPacket {
            field2: packet.field2.wrapping_add(1),
            field6: packet.field6,
            field11: packet.field11,
            field15: packet.field15,
            sequence: u32::MAX,
            timestamp: None,
            payload: Bytes::from_static(b"wrong-bridge"),
        }
        .encode()
        .unwrap();
        udp_server.send_to(&wrong_bridge, source).await.unwrap();
        let wrong_cid = TproxyUdpPacket {
            field2: packet.field2,
            field6: packet.field6.wrapping_add(1),
            field11: packet.field11,
            field15: packet.field15,
            sequence: u32::MAX,
            timestamp: None,
            payload: Bytes::from_static(b"wrong-cid"),
        }
        .encode()
        .unwrap();
        udp_server.send_to(&wrong_cid, source).await.unwrap();
        let response = TproxyUdpPacket {
            field2: packet.field2,
            field6: packet.field6,
            field11: packet.field11,
            field15: packet.field15,
            sequence: packet.sequence,
            timestamp: None,
            payload: Bytes::from_static(b"pong"),
        }
        .encode()
        .unwrap();
        udp_server.send_to(&response, source).await.unwrap();
    });

    let session = TproxyUdpSession::connect(TproxySessionConfig {
        tcp_host: "127.0.0.1".into(),
        tcp_port: tcp_address.port(),
        udp_peer: Some(udp_address),
        udp_local_bind: "127.0.0.1:0".parse().unwrap(),
        key_peer,
        key_peer_port,
        login: login(),
        login_packet_type: TproxyLoginPacketType::Ordinary,
        login_encryption: TproxyLoginEncryption::Plain,
        cid: 0x1234,
        bridge_field: None,
        transport: TproxyUdpTransport::NativeUdp,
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
    assert_eq!(
        source,
        Endpoint {
            host: "198.51.100.9".into(),
            port: 27015,
        }
    );
    server.await.unwrap();
}
