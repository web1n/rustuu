use std::net::{Ipv4Addr, SocketAddr};
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use hickory_resolver::proto::op::{Message, MessageType, OpCode, Query};
use hickory_resolver::proto::rr::rdata::A;
use hickory_resolver::proto::rr::{Name, RData, Record, RecordType};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::sync::{oneshot, Mutex};
use tokio::time::timeout;
use uu_proxy::{Backend, BoxStream, BoxUdpSession, Endpoint, ProxyError};
use uu_tun::{TunFlowKey, TunFlowProtocol};

use super::super::dns::TunDnsCache;
use super::{relay_tcp_flow, relay_tcp_flow_with_cache};

type EchoRequest = oneshot::Sender<(Endpoint, Option<String>)>;

struct EchoBackend {
    request: Mutex<Option<EchoRequest>>,
}

struct PausedReadBackend {
    upstream: Mutex<Option<BoxStream>>,
}

#[async_trait]
impl Backend for EchoBackend {
    async fn open(&self, target: Endpoint) -> Result<BoxStream, ProxyError> {
        self.open_with_sni(target, None).await
    }

    async fn open_with_sni(
        &self,
        target: Endpoint,
        sni: Option<&str>,
    ) -> Result<BoxStream, ProxyError> {
        if let Some(request) = self.request.lock().await.take() {
            let _ = request.send((target, sni.map(str::to_owned)));
        }
        let (client, mut server) = tokio::io::duplex(1024);
        tokio::spawn(async move {
            let mut buffer = [0u8; 1024];
            loop {
                let size = match server.read(&mut buffer).await {
                    Ok(0) | Err(_) => break,
                    Ok(size) => size,
                };
                if server.write_all(&buffer[..size]).await.is_err() {
                    break;
                }
            }
        });
        Ok(Box::new(client))
    }

    async fn open_udp(&self) -> Result<BoxUdpSession, ProxyError> {
        Err(ProxyError::Unsupported("unused in TCP test".to_owned()))
    }
}

#[async_trait]
impl Backend for PausedReadBackend {
    async fn open(&self, _target: Endpoint) -> Result<BoxStream, ProxyError> {
        self.upstream
            .lock()
            .await
            .take()
            .ok_or_else(|| ProxyError::Unsupported("TCP stream already taken".to_owned()))
    }

    async fn open_with_sni(
        &self,
        target: Endpoint,
        _sni: Option<&str>,
    ) -> Result<BoxStream, ProxyError> {
        self.open(target).await
    }

    async fn open_udp(&self) -> Result<BoxUdpSession, ProxyError> {
        Err(ProxyError::Unsupported("UDP unused in TCP test".to_owned()))
    }
}

#[tokio::test]
async fn relay_preserves_ip_target_and_bidirectional_bytes() {
    let (request_tx, request_rx) = oneshot::channel();
    let backend: Arc<dyn Backend> = Arc::new(EchoBackend {
        request: Mutex::new(Some(request_tx)),
    });
    let target = SocketAddr::from((Ipv4Addr::new(203, 0, 113, 11), 443));
    let (mut client, stream) = tokio::io::duplex(1024);
    let relay = tokio::spawn(relay_tcp_flow(stream, target, backend));

    client.write_all(b"hello").await.unwrap();
    let mut response = [0u8; 5];
    timeout(Duration::from_secs(1), client.read_exact(&mut response))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(&response, b"hello");
    client.shutdown().await.unwrap();
    relay.await.unwrap().unwrap();

    let (endpoint, sni) = timeout(Duration::from_secs(1), request_rx)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(endpoint.host, target.ip().to_string());
    assert_eq!(endpoint.port, target.port());
    assert_eq!(sni, None);
}

#[tokio::test]
async fn relay_backpressures_client_until_backend_reads_and_preserves_bytes() {
    let target = SocketAddr::from((Ipv4Addr::new(203, 0, 113, 12), 443));
    let (mut client, client_stream) = tokio::io::duplex(32);
    let (upstream, mut backend_peer) = tokio::io::duplex(32);
    let backend: Arc<dyn Backend> = Arc::new(PausedReadBackend {
        upstream: Mutex::new(Some(Box::new(upstream))),
    });
    let relay = tokio::spawn(relay_tcp_flow(client_stream, target, backend));

    let payload = vec![0x5a; 256 * 1024];
    let expected = payload.clone();
    let mut writer = tokio::spawn(async move {
        client.write_all(&payload).await?;
        client.shutdown().await
    });
    assert!(timeout(Duration::from_millis(50), &mut writer)
        .await
        .is_err());

    let reader = tokio::spawn(async move {
        let mut received = Vec::new();
        backend_peer.read_to_end(&mut received).await?;
        Ok::<_, std::io::Error>(received)
    });
    let received = timeout(Duration::from_secs(3), reader)
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    writer.await.unwrap().unwrap();
    assert_eq!(received, expected);
    timeout(Duration::from_secs(3), relay)
        .await
        .unwrap()
        .unwrap()
        .unwrap();
}

#[tokio::test(flavor = "current_thread")]
async fn tcp_flow_keeps_dns_mapping_snapshot_while_client_hello_is_pending() {
    let cache = Arc::new(TunDnsCache::default());
    let target_ip = Ipv4Addr::new(203, 0, 113, 44);
    add_dns_mapping(&cache, "old.example", target_ip, 41);
    let target = SocketAddr::from((target_ip, 443));
    let flow = TunFlowKey {
        protocol: TunFlowProtocol::Tcp,
        source: SocketAddr::from((Ipv4Addr::new(192, 0, 2, 44), 41044)),
        destination: target,
    };
    let (request_tx, mut request_rx) = oneshot::channel();
    let backend: Arc<dyn Backend> = Arc::new(EchoBackend {
        request: Mutex::new(Some(request_tx)),
    });
    let (mut client, stream) = tokio::io::duplex(1024);
    let partial_hello = [
        0x16, 0x03, 0x03, 0x00, 0x20, // handshake record with 32-byte payload
        0x01, 0x00, 0x00, 0x1c, // ClientHello with a 28-byte body
        0x03, 0x03, // only the legacy version has arrived
    ];
    client.write_all(&partial_hello).await.unwrap();

    let relay = tokio::spawn(relay_tcp_flow_with_cache(
        stream,
        target,
        flow,
        backend,
        cache.clone(),
        Duration::from_secs(10),
    ));

    // The relay has polled the stream but is still waiting for more of the
    // ClientHello. Its endpoint snapshot was taken before that first await.
    assert!(timeout(Duration::from_millis(20), &mut request_rx)
        .await
        .is_err());
    add_dns_mapping(&cache, "new.example", target_ip, 42);
    assert_eq!(
        cache.endpoint_for(target_ip.into(), 443).host,
        target_ip.to_string()
    );

    client.shutdown().await.unwrap();
    let (endpoint, sni) = timeout(Duration::from_secs(1), request_rx)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(endpoint.host, "old.example");
    assert_eq!(endpoint.port, 443);
    assert_eq!(sni, None);

    let mut echoed = vec![0; partial_hello.len()];
    timeout(Duration::from_secs(1), client.read_exact(&mut echoed))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(echoed, partial_hello);
    assert!(timeout(Duration::from_secs(1), relay)
        .await
        .unwrap()
        .unwrap()
        .is_ok());
}

fn add_dns_mapping(cache: &TunDnsCache, hostname: &str, address: Ipv4Addr, id: u16) {
    let name = Name::from_ascii(hostname).unwrap();
    let flow = TunFlowKey {
        protocol: TunFlowProtocol::Udp,
        source: SocketAddr::from((Ipv4Addr::new(192, 0, 2, 44), 53044)),
        destination: SocketAddr::from((Ipv4Addr::new(198, 51, 100, 53), 53)),
    };
    let mut query = Message::new(id, MessageType::Query, OpCode::Query);
    query.add_query(Query::query(name.clone(), RecordType::A));
    let mut response = Message::new(id, MessageType::Response, OpCode::Query);
    response.add_query(Query::query(name.clone(), RecordType::A));
    response.add_answer(Record::from_rdata(name, 60, RData::A(A(address))));

    cache.observe_query(&query.to_vec().unwrap(), flow);
    cache.observe_response(&response.to_vec().unwrap(), flow);
}
