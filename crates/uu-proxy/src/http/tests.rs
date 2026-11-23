use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::mpsc;
use tokio::time::timeout;

use crate::{Backend, BoxStream, Endpoint, ProxyError};

struct RecordedRequest {
    target: Endpoint,
    request: String,
}

struct CaptureBackend {
    requests: mpsc::UnboundedSender<RecordedRequest>,
}

struct OpenedTunnel {
    target: Endpoint,
    sni: Option<String>,
}

struct TunnelBackend {
    opened: mpsc::UnboundedSender<OpenedTunnel>,
}

#[async_trait]
impl Backend for CaptureBackend {
    async fn open(&self, target: Endpoint) -> Result<BoxStream, ProxyError> {
        let (client, mut upstream) = tokio::io::duplex(8192);
        let requests = self.requests.clone();
        tokio::spawn(async move {
            let mut request = Vec::new();
            let mut buffer = [0u8; 1024];
            loop {
                let size = upstream.read(&mut buffer).await.unwrap();
                if size == 0 {
                    break;
                }
                request.extend_from_slice(&buffer[..size]);
                if request.windows(4).any(|window| window == b"\r\n\r\n") {
                    break;
                }
            }
            requests
                .send(RecordedRequest {
                    target,
                    request: String::from_utf8(request).unwrap(),
                })
                .unwrap();
            upstream
                .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok")
                .await
                .unwrap();
            upstream.shutdown().await.unwrap();
        });
        Ok(Box::new(client))
    }
}

#[async_trait]
impl Backend for TunnelBackend {
    async fn open(&self, target: Endpoint) -> Result<BoxStream, ProxyError> {
        self.open_with_sni(target, None).await
    }

    async fn open_with_sni(
        &self,
        target: Endpoint,
        sni: Option<&str>,
    ) -> Result<BoxStream, ProxyError> {
        self.opened
            .send(OpenedTunnel {
                target,
                sni: sni.map(str::to_string),
            })
            .map_err(|_| ProxyError::Unsupported("test receiver closed".into()))?;
        let (client, mut upstream) = tokio::io::duplex(1024);
        tokio::spawn(async move {
            let mut request = Vec::new();
            upstream.read_to_end(&mut request).await.unwrap();
            upstream.write_all(&request).await.unwrap();
            upstream.shutdown().await.unwrap();
        });
        Ok(Box::new(client))
    }
}

#[tokio::test]
async fn forward_proxy_converts_absolute_uri_and_removes_proxy_headers() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let proxy_addr = listener.local_addr().unwrap();
    let (requests_tx, mut requests_rx) = mpsc::unbounded_channel();
    let backend = Arc::new(CaptureBackend {
        requests: requests_tx,
    });
    let server = tokio::spawn(async move {
        let (client, _) = listener.accept().await.unwrap();
        super::handle(client, backend).await.unwrap();
    });

    let mut client = TcpStream::connect(proxy_addr).await.unwrap();
    client
        .write_all(
            b"GET http://example.test:8080/a?q=1 HTTP/1.1\r\n\
                  Host: example.test:8080\r\n\
                  Proxy-Authorization: Basic secret\r\n\
                  Proxy-Connection: keep-alive\r\n\
                  Connection: keep-alive, x-private\r\n\
                  Keep-Alive: timeout=5\r\n\
                  X-Private: secret\r\n\
                  TE: trailers\r\n\
                  \r\n",
        )
        .await
        .unwrap();
    let mut response = Vec::new();
    timeout(Duration::from_secs(2), client.read_to_end(&mut response))
        .await
        .unwrap()
        .unwrap();
    assert!(response.starts_with(b"HTTP/1.1 200 OK\r\n"));
    assert!(response.ends_with(b"ok"));

    let recorded = timeout(Duration::from_secs(2), requests_rx.recv())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(recorded.target.host, "example.test");
    assert_eq!(recorded.target.port, 8080);
    assert!(recorded.request.starts_with("GET /a?q=1 HTTP/1.1\r\n"));
    assert!(!recorded
        .request
        .to_ascii_lowercase()
        .contains("proxy-authorization"));
    assert!(!recorded
        .request
        .to_ascii_lowercase()
        .contains("proxy-connection"));
    assert!(!recorded
        .request
        .to_ascii_lowercase()
        .contains("connection:"));
    assert!(!recorded
        .request
        .to_ascii_lowercase()
        .contains("keep-alive:"));
    assert!(!recorded.request.to_ascii_lowercase().contains("x-private:"));
    assert!(!recorded.request.to_ascii_lowercase().contains("te:"));
    server.await.unwrap();
}

#[tokio::test]
async fn connect_establishes_tunnel_and_bridges_bytes_after_upgrade() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let proxy_addr = listener.local_addr().unwrap();
    let (opened_tx, mut opened_rx) = mpsc::unbounded_channel();
    let backend = Arc::new(TunnelBackend { opened: opened_tx });
    let server = tokio::spawn(async move {
        let (client, _) = listener.accept().await.unwrap();
        super::handle(client, backend).await.unwrap();
    });

    let mut client = TcpStream::connect(proxy_addr).await.unwrap();
    client
        .write_all(
            b"CONNECT tunnel.example:443 HTTP/1.1\r\n\
                  Host: tunnel.example:443\r\n\
                  Proxy-Authorization: Basic secret\r\n\
                  \r\n",
        )
        .await
        .unwrap();
    let mut response = Vec::new();
    let mut buffer = [0u8; 1024];
    loop {
        let size = timeout(Duration::from_secs(2), client.read(&mut buffer))
            .await
            .unwrap()
            .unwrap();
        assert_ne!(size, 0, "proxy closed before CONNECT response");
        response.extend_from_slice(&buffer[..size]);
        if response.windows(4).any(|window| window == b"\r\n\r\n") {
            break;
        }
    }
    assert!(response.starts_with(b"HTTP/1.1 200 OK\r\n"));

    client.write_all(b"tunnel-data").await.unwrap();
    client.shutdown().await.unwrap();
    let mut tunnel_response = Vec::new();
    timeout(
        Duration::from_secs(2),
        client.read_to_end(&mut tunnel_response),
    )
    .await
    .unwrap()
    .unwrap();
    assert_eq!(tunnel_response, b"tunnel-data");

    let opened = timeout(Duration::from_secs(1), opened_rx.recv())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(opened.target.host, "tunnel.example");
    assert_eq!(opened.target.port, 443);
    assert_eq!(opened.sni, None);
    server.await.unwrap();
}
