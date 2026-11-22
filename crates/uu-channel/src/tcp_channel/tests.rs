use std::net::{IpAddr, Ipv4Addr};
use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use uu_proto::frame::{encode_length_prefixed, DEFAULT_MAX_FRAME};
use uu_proto::proxy_packet;

use super::{open_ip, read_open_reply};
use crate::error::ChannelError;
use crate::RawConfig;

fn config(port: u16) -> RawConfig {
    RawConfig {
        data_host: "127.0.0.1".to_owned(),
        data_port: port,
        tcp_channel_mode: crate::TcpChannelMode::LegacyRaw,
        update_sni_port: None,
        session_id: 7,
        xor_key: 0x3e,
        connect_timeout: Duration::from_secs(1),
        udp_over_tcp: None,
        udp_header_extend_size: None,
        udp_use_new_proto: None,
    }
}

fn response(command: u32, json: &[u8]) -> Vec<u8> {
    let packet = proxy_packet::encode(command, json, None);
    encode_length_prefixed(&packet, DEFAULT_MAX_FRAME)
        .expect("test response fits")
        .to_vec()
}

#[tokio::test]
async fn reads_successful_command9_response() {
    let (mut writer, mut reader) = tokio::io::duplex(1024);
    writer
        .write_all(&response(9, br#"{"result":0}"#))
        .await
        .unwrap();
    assert_eq!(read_open_reply(&mut reader).await.unwrap(), 0);
}

#[tokio::test]
async fn rejects_non_command9_response() {
    let (mut writer, mut reader) = tokio::io::duplex(1024);
    writer
        .write_all(&response(8, br#"{"result":0}"#))
        .await
        .unwrap();
    assert!(matches!(
        read_open_reply(&mut reader).await,
        Err(ChannelError::TcpUnexpectedCommand(8))
    ));
}

#[tokio::test]
async fn preserves_nonzero_result_for_caller() {
    let (mut writer, mut reader) = tokio::io::duplex(1024);
    writer
        .write_all(&response(9, br#"{"result":7}"#))
        .await
        .unwrap();
    assert_eq!(read_open_reply(&mut reader).await.unwrap(), 7);
}

#[tokio::test]
async fn performs_command8_9_and_preserves_raw_xor_stream() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let server = tokio::spawn(async move {
        let (mut stream, _) = listener.accept().await.unwrap();
        let mut length = [0u8; 4];
        stream.read_exact(&mut length).await.unwrap();
        let length = u32::from_be_bytes(length) as usize;
        let mut request = vec![0u8; length];
        stream.read_exact(&mut request).await.unwrap();
        let packet = proxy_packet::decode(&request).unwrap();
        assert_eq!(packet.command, Some(8));
        let payload = packet.encrypted.unwrap();
        let json: serde_json::Value = serde_json::from_slice(&payload).unwrap();
        assert_eq!(json["session_id"], 7);
        assert_eq!(json["dst_ip"], "198.51.100.9");
        assert_eq!(json["dst_port"], 443);
        assert_eq!(json["need_responce"], 1);

        let response = response(9, br#"{"result":0}"#);
        let mut wire = b"hello".to_vec();
        uu_crypto::xor::apply(&mut wire, 0x3e);
        stream.write_all(&response).await.unwrap();
        stream.write_all(&wire).await.unwrap();

        let mut echoed = [0u8; 5];
        stream.read_exact(&mut echoed).await.unwrap();
        assert_eq!(echoed, [0x56, 0x5b, 0x52, 0x52, 0x51]);
    });

    let mut channel = open_ip(
        &config(port),
        IpAddr::V4(Ipv4Addr::new(198, 51, 100, 9)),
        443,
    )
    .await
    .unwrap();
    let mut received = [0u8; 5];
    channel.read_exact(&mut received).await.unwrap();
    assert_eq!(&received, b"hello");
    channel.write_all(b"hello").await.unwrap();
    server.await.unwrap();
}

#[tokio::test]
async fn reports_truncated_command9_length_details() {
    let (mut writer, mut reader) = tokio::io::duplex(1024);
    writer.write_all(&[0, 0]).await.unwrap();
    drop(writer);
    let error = read_open_reply(&mut reader).await.unwrap_err().to_string();
    assert!(error.contains("command 9 length is truncated"));
}

#[tokio::test]
async fn reports_truncated_command9_body_details() {
    let (mut writer, mut reader) = tokio::io::duplex(1024);
    writer.write_all(&[0, 0, 0, 4, 1, 2]).await.unwrap();
    drop(writer);
    let error = read_open_reply(&mut reader).await.unwrap_err().to_string();
    assert!(error.contains("command 9 body is truncated"));
}
