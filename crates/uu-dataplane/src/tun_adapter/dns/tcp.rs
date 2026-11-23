use std::io;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::time::timeout;
use uu_proxy::{Backend, BoxStream, Endpoint, ProxyError};
use uu_tun::TunFlowKey;

use super::{resolve_query, TunDnsCache};

pub(in crate::tun_adapter) async fn relay_dns_tcp_flow<S>(
    mut client: S,
    target: SocketAddr,
    flow: TunFlowKey,
    backend: Arc<dyn Backend>,
    dns_cache: Arc<TunDnsCache>,
    connect_timeout: Duration,
) -> Result<(), ProxyError>
where
    S: AsyncRead + AsyncWrite + Unpin + Send,
{
    let target = Endpoint {
        host: target.ip().to_string(),
        port: target.port(),
    };
    let mut upstream = None;

    loop {
        let query = read_dns_message(&mut client).await?;
        let Some(query) = query else {
            return Ok(());
        };
        dns_cache.observe_query(&query, flow);

        let response = match resolve_query(backend.as_ref(), &query).await? {
            Some(response) => response,
            None => {
                forward_query(&backend, &target, &query, connect_timeout, &mut upstream).await?
            }
        };
        dns_cache.observe_response(&response, flow);
        write_dns_message(&mut client, &response).await?;
    }
}

async fn forward_query(
    backend: &Arc<dyn Backend>,
    target: &Endpoint,
    query: &[u8],
    connect_timeout: Duration,
    upstream: &mut Option<BoxStream>,
) -> Result<Vec<u8>, ProxyError> {
    if upstream.is_none() {
        *upstream = Some(
            timeout(connect_timeout, backend.open_with_sni(target.clone(), None))
                .await
                .map_err(|_| dns_timeout_error())??,
        );
    }
    let stream = upstream.as_mut().expect("upstream was opened above");
    write_dns_message(stream, query).await?;
    timeout(connect_timeout, read_dns_message(stream))
        .await
        .map_err(|_| dns_timeout_error())??
        .ok_or_else(|| {
            ProxyError::Io(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "DNS upstream closed without a response",
            ))
        })
}

async fn read_dns_message<S>(stream: &mut S) -> io::Result<Option<Vec<u8>>>
where
    S: AsyncRead + Unpin,
{
    let mut length = [0u8; 2];
    if stream.read(&mut length[..1]).await? == 0 {
        return Ok(None);
    }
    stream.read_exact(&mut length[1..]).await?;

    let mut message = vec![0; usize::from(u16::from_be_bytes(length))];
    if message.is_empty() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "DNS-over-TCP message is empty",
        ));
    }
    stream.read_exact(&mut message).await?;
    Ok(Some(message))
}

async fn write_dns_message<S>(stream: &mut S, message: &[u8]) -> io::Result<()>
where
    S: AsyncWrite + Unpin,
{
    let length = u16::try_from(message.len()).map_err(|_| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            "DNS-over-TCP message exceeds the protocol limit",
        )
    })?;
    stream.write_all(&length.to_be_bytes()).await?;
    stream.write_all(message).await
}

fn dns_timeout_error() -> ProxyError {
    ProxyError::Io(io::Error::new(
        io::ErrorKind::TimedOut,
        "TUN DNS-over-TCP upstream timed out",
    ))
}

#[cfg(test)]
mod tests {
    use std::io;
    use std::net::{Ipv4Addr, SocketAddr};
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;
    use std::time::Duration;

    use async_trait::async_trait;
    use hickory_resolver::proto::op::{Message, MessageType, OpCode, Query};
    use hickory_resolver::proto::rr::rdata::A;
    use hickory_resolver::proto::rr::{Name, RData, Record, RecordType};
    use tokio::io::duplex;
    use tokio::time::timeout;
    use uu_proxy::{Backend, BoxStream, Endpoint, ProxyError};
    use uu_tun::{TunFlowKey, TunFlowProtocol};

    use super::{read_dns_message, relay_dns_tcp_flow, write_dns_message};
    use crate::tun_adapter::dns::TunDnsCache;

    struct DnsBackend {
        intercepted: AtomicUsize,
        opened: AtomicUsize,
    }

    #[async_trait]
    impl Backend for DnsBackend {
        async fn open(&self, _target: Endpoint) -> Result<BoxStream, ProxyError> {
            self.opened.fetch_add(1, Ordering::Relaxed);
            let (client, mut server) = duplex(4096);
            tokio::spawn(async move {
                while let Ok(Some(query)) = read_dns_message(&mut server).await {
                    let Ok(query) = Message::from_vec(&query) else {
                        return;
                    };
                    let mut response =
                        Message::new(query.metadata.id, MessageType::Response, OpCode::Query);
                    response.add_queries(query.queries);
                    if let Ok(response) = response.to_vec() {
                        if write_dns_message(&mut server, &response).await.is_err() {
                            return;
                        }
                    }
                }
            });
            Ok(Box::new(client))
        }

        async fn resolve_dns_query(&self, bytes: &[u8]) -> Result<Option<Vec<u8>>, ProxyError> {
            let query = Message::from_vec(bytes)
                .map_err(|error| ProxyError::Io(io::Error::other(error)))?;
            let hostname = query.queries[0].name().to_ascii();
            if hostname != "accelerated.example." {
                return Ok(None);
            }
            self.intercepted.fetch_add(1, Ordering::Relaxed);
            let question = query.queries[0].clone();
            let mut response =
                Message::new(query.metadata.id, MessageType::Response, OpCode::Query);
            response.add_query(question.clone());
            response.add_answer(Record::from_rdata(
                question.name().clone(),
                30,
                RData::A(A::new(203, 0, 113, 8)),
            ));
            response
                .to_vec()
                .map(Some)
                .map_err(|error| ProxyError::Io(io::Error::other(error)))
        }
    }

    #[tokio::test]
    async fn dns_tcp_handles_hosts_and_rule_queries_and_reuses_the_original_upstream() {
        let backend = Arc::new(DnsBackend {
            intercepted: AtomicUsize::new(0),
            opened: AtomicUsize::new(0),
        });
        let cache = Arc::new(TunDnsCache::default());
        let flow = TunFlowKey {
            protocol: TunFlowProtocol::Tcp,
            source: SocketAddr::from(([192, 0, 2, 2], 53000)),
            destination: SocketAddr::from(([198, 51, 100, 53], 53)),
        };
        let (mut client, relay) = duplex(4096);
        let task = tokio::spawn(relay_dns_tcp_flow(
            relay,
            flow.destination,
            flow,
            backend.clone(),
            cache.clone(),
            Duration::from_secs(1),
        ));

        for (id, hostname) in [
            (1, "example.ruu"),
            (2, "accelerated.example"),
            (3, "ordinary.example"),
            (4, "another-ordinary.example"),
        ] {
            let request = query(id, hostname);
            write_dns_message(&mut client, &request).await.unwrap();
            let response = read_dns_message(&mut client).await.unwrap().unwrap();
            let response = Message::from_vec(&response).unwrap();
            assert_eq!(response.metadata.id, id);

            if id == 1 {
                assert!(matches!(
                    response.answers[0].data,
                    RData::A(address) if address.0 == Ipv4Addr::new(11, 4, 5, 14)
                ));
            }
        }

        assert_eq!(backend.intercepted.load(Ordering::Relaxed), 1);
        assert_eq!(backend.opened.load(Ordering::Relaxed), 1);
        assert_eq!(
            cache.hostname_for(Ipv4Addr::new(11, 4, 5, 14).into()),
            Some("example.ruu".to_owned())
        );

        drop(client);
        timeout(Duration::from_secs(1), task)
            .await
            .unwrap()
            .unwrap()
            .unwrap();
    }

    fn query(id: u16, hostname: &str) -> Vec<u8> {
        let mut message = Message::new(id, MessageType::Query, OpCode::Query);
        message.add_query(Query::query(
            Name::from_ascii(hostname).unwrap(),
            RecordType::A,
        ));
        message.to_vec().unwrap()
    }
}
