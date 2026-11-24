use std::collections::HashMap;
use std::time::Duration;

use base64::{engine::general_purpose::STANDARD, Engine};
use md5::{Digest, Md5};
use reqwest::StatusCode;
use serde_json::json;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::mpsc;
use tokio::time::timeout;

use super::{AccountClient, APP_KEY};
use crate::crypto::{decrypt, device_key, encrypt, quote};
use crate::AccountError;

struct CapturedRequest {
    request_line: String,
    headers: HashMap<String, String>,
    body: Vec<u8>,
}

async fn capture_request(stream: &mut TcpStream) -> CapturedRequest {
    let mut bytes = Vec::new();
    let mut buffer = [0u8; 2048];
    let header_end = loop {
        if let Some(index) = bytes.windows(4).position(|window| window == b"\r\n\r\n") {
            break index;
        }
        let size = stream.read(&mut buffer).await.unwrap();
        assert_ne!(size, 0, "client closed before sending HTTP headers");
        bytes.extend_from_slice(&buffer[..size]);
    };
    let head = String::from_utf8(bytes[..header_end].to_vec()).unwrap();
    let mut lines = head.split("\r\n");
    let request_line = lines.next().unwrap().to_string();
    let headers = lines
        .filter_map(|line| {
            let (name, value) = line.split_once(':')?;
            Some((name.trim().to_ascii_lowercase(), value.trim().to_string()))
        })
        .collect::<HashMap<_, _>>();
    let content_length = headers
        .get("content-length")
        .and_then(|value| value.parse::<usize>().ok())
        .unwrap_or_default();
    let body_start = header_end + 4;
    while bytes.len() < body_start + content_length {
        let size = stream.read(&mut buffer).await.unwrap();
        assert_ne!(size, 0, "client closed before sending the full body");
        bytes.extend_from_slice(&buffer[..size]);
    }
    CapturedRequest {
        request_line,
        headers,
        body: bytes[body_start..body_start + content_length].to_vec(),
    }
}

async fn local_server(
    status: StatusCode,
    headers: &[(&str, &str)],
    body: Vec<u8>,
) -> (
    String,
    mpsc::UnboundedReceiver<CapturedRequest>,
    tokio::task::JoinHandle<()>,
) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let (captured_tx, captured_rx) = mpsc::unbounded_channel();
    let headers = headers
        .iter()
        .map(|(name, value)| format!("{name}: {value}\r\n"))
        .collect::<String>();
    let body_length = body.len();
    let server = tokio::spawn(async move {
        let (mut stream, _) = listener.accept().await.unwrap();
        let captured = capture_request(&mut stream).await;
        captured_tx.send(captured).unwrap();
        let response = format!(
            "HTTP/1.1 {} {}\r\n{headers}Content-Length: {body_length}\r\nConnection: close\r\n\r\n",
            status.as_u16(),
            status.canonical_reason().unwrap_or("Response")
        );
        stream.write_all(response.as_bytes()).await.unwrap();
        stream.write_all(&body).await.unwrap();
        stream.shutdown().await.unwrap();
    });
    (format!("http://{address}"), captured_rx, server)
}

#[tokio::test]
async fn request_signs_and_encrypts_payload_and_decrypts_rotated_session_response() {
    let device_id = "device-id";
    let response_json = br#"{"status":"ok","accepted":true}"#;
    let encrypted_response =
        STANDARD.encode(encrypt(response_json, &device_key(device_id)).unwrap());
    let (base_url, mut captured_rx, server) = local_server(
        StatusCode::OK,
        &[("Encryption", "true"), ("Ntes-UU", "rotated-session")],
        encrypted_response.into_bytes(),
    )
    .await;
    let mut client = AccountClient::new(device_id.to_string());
    client.session = Some("old-session".to_string());
    let payload = json!({"mobile": "13800138000", "code": "123456"});

    let result = timeout(
        Duration::from_secs(2),
        client.request_at(&base_url, "account/login", Some(payload)),
    )
    .await
    .unwrap()
    .unwrap();
    let captured = timeout(Duration::from_secs(1), captured_rx.recv())
        .await
        .unwrap()
        .unwrap();

    assert_eq!(captured.request_line, "POST /app/account/login HTTP/1.1");
    assert_eq!(
        captured.headers.get("ntes-uu").map(String::as_str),
        Some("old-session")
    );
    assert_eq!(
        captured.headers.get("ead").map(String::as_str),
        Some("fgxkeg-kf")
    );
    assert_eq!(
        captured.headers.get("systemtype").map(String::as_str),
        Some("android")
    );
    assert_eq!(
        captured.headers.get("appversioncode").map(String::as_str),
        Some("6.5.3")
    );
    assert_eq!(
        captured.headers.get("appversion").map(String::as_str),
        Some("645")
    );
    assert_eq!(
        captured.headers.get("content-type").map(String::as_str),
        Some("text/plain; charset=utf-8")
    );

    let seed = captured
        .headers
        .get("seed")
        .unwrap()
        .parse::<u64>()
        .unwrap();
    let clear_payload = br#"{"code":"123456","mobile":"13800138000"}"#;
    let signature = format!(
        "seed={seed}&key={APP_KEY}&post_content={}",
        quote(std::str::from_utf8(clear_payload).unwrap())
    );
    let expected_sign = format!("{:X}", Md5::digest(signature.as_bytes()));
    assert_eq!(
        captured.headers.get("sign").map(String::as_str),
        Some(expected_sign.as_str())
    );
    let encrypted_payload = STANDARD.decode(&captured.body).unwrap();
    assert_eq!(
        decrypt(&encrypted_payload, &device_key(device_id)).unwrap(),
        clear_payload
    );
    assert_eq!(result, json!({"status":"ok","accepted":true}));
    assert_eq!(client.session.as_deref(), Some("rotated-session"));
    server.await.unwrap();
}

#[tokio::test]
async fn request_without_payload_keeps_empty_body_and_maps_unauthorized_to_expired_session() {
    let (base_url, mut captured_rx, server) = local_server(
        StatusCode::UNAUTHORIZED,
        &[("Ntes-UU", "must-not-rotate")],
        Vec::new(),
    )
    .await;
    let mut client = AccountClient::new("device-id".to_string());
    client.session = Some("old-session".to_string());

    let result = timeout(
        Duration::from_secs(2),
        client.request_at(&base_url, "auth", None),
    )
    .await
    .unwrap();
    assert!(matches!(result, Err(AccountError::SessionExpired)));
    let captured = timeout(Duration::from_secs(1), captured_rx.recv())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(captured.request_line, "POST /app/auth HTTP/1.1");
    assert!(captured.body.is_empty());
    assert!(captured.headers.get("sign").unwrap().len() == 32);
    assert_eq!(client.session.as_deref(), Some("old-session"));
    server.await.unwrap();
}

#[tokio::test]
async fn explicitly_plain_response_is_parsed_and_no_payload_signature_omits_post_content() {
    let response = br#"{"status":"ok","token":"plain-token"}"#.to_vec();
    let (base_url, mut captured_rx, server) = local_server(
        StatusCode::OK,
        &[("Encryption", "false"), ("Ntes-UU", "plain-session")],
        response,
    )
    .await;
    let mut client = AccountClient::new("device-id".to_string());

    let result = timeout(
        Duration::from_secs(2),
        client.request_at(&base_url, "auth", None),
    )
    .await
    .unwrap()
    .unwrap();
    let captured = timeout(Duration::from_secs(1), captured_rx.recv())
        .await
        .unwrap()
        .unwrap();

    assert!(captured.body.is_empty());
    let seed = captured
        .headers
        .get("seed")
        .unwrap()
        .parse::<u64>()
        .unwrap();
    let signature = format!("seed={seed}&key={APP_KEY}");
    let expected_sign = format!("{:X}", Md5::digest(signature.as_bytes()));
    assert_eq!(captured.headers.get("sign"), Some(&expected_sign));
    assert_eq!(result["token"], "plain-token");
    assert_eq!(client.session.as_deref(), Some("plain-session"));
    server.await.unwrap();
}
