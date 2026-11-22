use super::{apply_port_offset, update_sni_port};
use crate::raw_channel::RawChannel;
use crate::RawConfig;
use ring::aead::{self, Aad, LessSafeKey, Nonce, UnboundKey};
use std::net::{IpAddr, Ipv4Addr};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::sync::oneshot;

#[test]
fn update_port_offset_checks_u16_bounds() {
    assert_eq!(apply_port_offset(443, 6030).unwrap(), 6473);
    assert!(apply_port_offset(443, -444).is_err());
    assert!(apply_port_offset(443, i32::MAX).is_err());
}

#[test]
fn prefers_absolute_update_port_over_offset() {
    let config = RawConfig {
        data_host: "127.0.0.1".to_string(),
        data_port: 1,
        tcp_channel_mode: crate::TcpChannelMode::LegacyRaw,
        update_sni_port: Some(5556),
        session_id: 1,
        xor_key: 0,
        connect_timeout: Duration::from_secs(1),
        udp_over_tcp: None,
        udp_header_extend_size: None,
        udp_use_new_proto: None,
    };
    assert_eq!(update_sni_port(&config, 6030).unwrap(), 5556);
}

#[tokio::test]
async fn update_sni_sends_header_with_first_payload() {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let offset = i32::from(port) - 443;
    let (accepted_tx, accepted_rx) = oneshot::channel();
    let (deferred_tx, deferred_rx) = oneshot::channel();
    let (received_tx, received_rx) = oneshot::channel();
    let domain = "example.com";
    let header_len = 7 + 1 + 12 + domain.len() + 16;

    tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        accepted_tx.send(()).unwrap();

        let mut probe = [0u8; 1];
        let deferred = tokio::time::timeout(Duration::from_millis(100), socket.read(&mut probe))
            .await
            .is_err();
        deferred_tx.send(deferred).unwrap();
        if !deferred {
            return;
        }

        let mut header = vec![0u8; header_len];
        socket.read_exact(&mut header).await.unwrap();
        let mut payload = vec![0u8; 4];
        socket.read_exact(&mut payload).await.unwrap();
        let mut response = [0x15, 0x03, 0x01, 0x00, 0x02, 0x02, 0x28];
        uu_crypto::xor::apply(&mut response, 0x5a);
        socket.write_all(&response).await.unwrap();
        received_tx.send((header, payload)).unwrap();
    });

    let config = RawConfig {
        data_host: "127.0.0.1".to_string(),
        data_port: 1,
        tcp_channel_mode: crate::TcpChannelMode::LegacyRaw,
        update_sni_port: Some(port),
        session_id: 1,
        // Deliberately keep the mainlink/session key non-zero. The
        // router 55 55 payload must still use only the SNI channel key.
        xor_key: 0xa5,
        connect_timeout: Duration::from_secs(1),
        udp_over_tcp: None,
        udp_header_extend_size: None,
        udp_use_new_proto: None,
    };
    let mut stream = RawChannel::open_update_sni(
        &config,
        IpAddr::V4(Ipv4Addr::LOCALHOST),
        domain,
        443,
        offset,
        0x5a,
    )
    .await
    .unwrap();

    accepted_rx.await.unwrap();
    assert!(deferred_rx.await.unwrap());

    stream.write_all(b"\x16\x03\x01\x00").await.unwrap();
    let (header, payload) = received_rx.await.unwrap();

    let mut decoded_header = header;
    uu_crypto::xor::apply(&mut decoded_header, 0x5a);
    assert_eq!(
        &decoded_header[..7],
        &[
            0x55,
            0x55,
            0x01,
            0x01,
            0x01,
            0xbb,
            (1 + 12 + domain.len() + 16) as u8,
        ]
    );
    assert_eq!(decoded_header[6] as usize, 1 + 12 + domain.len() + 16);
    assert_eq!(decoded_header.len(), header_len);
    assert_eq!(decoded_header[7], 0x0c);

    let mut key_material = [b'U'; 16];
    let key_text = format!("127.0.0.1:{port}");
    let key_text = key_text.as_bytes();
    let key_len = key_text.len().min(16);
    key_material[..key_len].copy_from_slice(&key_text[..key_len]);
    let key = LessSafeKey::new(UnboundKey::new(&aead::AES_128_GCM, &key_material).unwrap());
    let mut encrypted_address = decoded_header[8..].to_vec();
    let nonce = Nonce::try_assume_unique_for_key(&encrypted_address[..12]).unwrap();
    let plaintext = key
        .open_in_place(nonce, Aad::empty(), &mut encrypted_address[12..])
        .unwrap();
    assert_eq!(plaintext, domain.as_bytes());

    let expected_payload = [0x4c, 0x59, 0x5b, 0x5a];
    assert_eq!(payload, expected_payload);

    let mut response = [0u8; 7];
    stream.read_exact(&mut response).await.unwrap();
    assert_eq!(response, [0x15, 0x03, 0x01, 0x00, 0x02, 0x02, 0x28]);
}
