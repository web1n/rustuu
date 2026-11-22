use std::future::Future;
use std::io;
use std::net::SocketAddr;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use hickory_resolver::net::runtime::{
    iocompat::AsyncIoTokioAsStd, RuntimeProvider, TokioHandle, TokioTime,
};
use hickory_resolver::proto::op::{Message, MessageType, OpCode};
use hickory_resolver::proto::rr::DNSClass;
use hickory_resolver::{net::NetError, Resolver};

use crate::config::RawConfig;
use crate::error::ChannelError;
use crate::raw_channel::RawChannel;
use crate::stream::XorStream;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TunnelDnsTransport {
    Udp53,
    Doh,
    Dot,
}

impl TunnelDnsTransport {
    pub fn from_env() -> Self {
        Self::from_value(std::env::var("RUSTUU_TUNNEL_DNS_TRANSPORT").ok().as_deref())
    }

    fn from_value(value: Option<&str>) -> Self {
        match value.map(str::to_ascii_lowercase).as_deref() {
            Some("doh") => Self::Doh,
            Some("dot") => Self::Dot,
            _ => Self::Udp53,
        }
    }
}

#[derive(Clone)]
struct UuRuntimeProvider {
    configs: Arc<Vec<RawConfig>>,
    handle: TokioHandle,
}

impl RuntimeProvider for UuRuntimeProvider {
    type Handle = TokioHandle;
    type Timer = TokioTime;
    type Udp = crate::TunneledDnsUdpSocket;
    type Tcp = AsyncIoTokioAsStd<XorStream>;

    fn create_handle(&self) -> Self::Handle {
        self.handle.clone()
    }

    fn connect_tcp(
        &self,
        server_addr: SocketAddr,
        _bind_addr: Option<SocketAddr>,
        wait_for: Option<Duration>,
    ) -> Pin<Box<dyn Send + Future<Output = Result<Self::Tcp, io::Error>>>> {
        let configs = self.configs.clone();
        Box::pin(async move {
            let connect = async move {
                let mut last_error = None;
                for config in configs.iter() {
                    match RawChannel::open_ip(config, server_addr.ip(), server_addr.port()).await {
                        Ok(stream) => return Ok(AsyncIoTokioAsStd(stream)),
                        Err(error) => {
                            last_error = Some(io::Error::other(error.to_string()));
                        }
                    }
                }
                Err(last_error.unwrap_or_else(|| {
                    io::Error::new(io::ErrorKind::NotConnected, "no UU data channel available")
                }))
            };
            match tokio::time::timeout(wait_for.unwrap_or(Duration::from_secs(5)), connect).await {
                Ok(result) => result,
                Err(_) => Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    "UU DNS transport connect timed out",
                )),
            }
        })
    }

    fn bind_udp(
        &self,
        local_addr: SocketAddr,
        server_addr: SocketAddr,
    ) -> Pin<Box<dyn Send + Future<Output = Result<Self::Udp, io::Error>>>> {
        let configs = self.configs.clone();
        Box::pin(async move {
            let mut last_error = None;
            for config in configs.iter().cloned() {
                match crate::TunneledDnsUdpSocket::connect(config, local_addr, server_addr).await {
                    Ok(socket) => return Ok(socket),
                    Err(error) => last_error = Some(error),
                }
            }
            Err(last_error.unwrap_or_else(|| {
                io::Error::new(io::ErrorKind::NotConnected, "no UU data channel available")
            }))
        })
    }
}

pub struct TunneledResolver {
    resolver: Arc<Resolver<UuRuntimeProvider>>,
}

impl TunneledResolver {
    pub async fn resolve_host(&self, host: &str, port: u16) -> io::Result<Vec<SocketAddr>> {
        uu_net::resolve_host_with(&self.resolver, host, port).await
    }

    /// Resolves one DNS wire query through the UU data channel and returns a
    /// response using the client's transaction ID and question.
    pub async fn resolve_dns_query(&self, query: &[u8]) -> io::Result<Vec<u8>> {
        let request = Message::from_vec(query).map_err(io::Error::other)?;
        if request.metadata.message_type != MessageType::Query
            || request.metadata.op_code != OpCode::Query
            || request.metadata.truncation
            || request.queries.len() != 1
            || request.queries[0].query_class() != DNSClass::IN
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "expected one standard DNS question",
            ));
        }

        let question = &request.queries[0];
        let lookup = self
            .resolver
            .lookup(question.name().clone(), question.query_type())
            .await
            .map_err(io::Error::other)?;
        response_for_query(&request, lookup.message().clone())
    }
}

fn response_for_query(request: &Message, mut response: Message) -> io::Result<Vec<u8>> {
    response.metadata.id = request.metadata.id;
    response.metadata.recursion_desired = request.metadata.recursion_desired;
    response.queries.clone_from(&request.queries);
    response.edns.clone_from(&request.edns);
    response.to_vec().map_err(io::Error::other)
}

pub fn build_tunneled_resolver(
    configs: Vec<RawConfig>,
) -> Result<Arc<TunneledResolver>, ChannelError> {
    build_tunneled_resolver_with_transport(configs, TunnelDnsTransport::Udp53)
}

pub fn build_tunneled_resolver_with_transport(
    configs: Vec<RawConfig>,
    transport: TunnelDnsTransport,
) -> Result<Arc<TunneledResolver>, ChannelError> {
    let provider = UuRuntimeProvider {
        configs: Arc::new(configs),
        handle: TokioHandle::default(),
    };
    let dns_transport = match transport {
        TunnelDnsTransport::Udp53 => uu_net::DnsTransport::Udp53,
        TunnelDnsTransport::Doh => uu_net::DnsTransport::Doh,
        TunnelDnsTransport::Dot => uu_net::DnsTransport::Dot,
    };
    let resolver =
        uu_net::build_dns_resolver(uu_net::TUNNEL_DNS_ENDPOINTS, dns_transport, provider)
            .map_err(|error: NetError| ChannelError::Resolver(error.to_string()))?;
    Ok(Arc::new(TunneledResolver {
        resolver: Arc::new(resolver),
    }))
}

#[cfg(test)]
mod tests {
    use hickory_resolver::proto::op::{Message, MessageType, OpCode, Query};
    use hickory_resolver::proto::rr::rdata::A;
    use hickory_resolver::proto::rr::{Name, RData, Record, RecordType};

    use super::response_for_query;
    use super::TunnelDnsTransport;

    #[test]
    fn tunnel_dns_transport_defaults_to_udp53() {
        assert_eq!(
            TunnelDnsTransport::from_value(Some("dot")),
            TunnelDnsTransport::Dot
        );
        assert_eq!(
            TunnelDnsTransport::from_value(None),
            TunnelDnsTransport::Udp53
        );
        assert_eq!(
            TunnelDnsTransport::from_value(Some("udp")),
            TunnelDnsTransport::Udp53
        );
        assert_eq!(
            TunnelDnsTransport::from_value(Some("DoT")),
            TunnelDnsTransport::Dot
        );
    }

    #[test]
    fn tunneled_dns_response_restores_the_original_query_header() {
        let mut request = Message::new(41, MessageType::Query, OpCode::Query);
        request.add_query(Query::query(
            Name::from_ascii("game.example").unwrap(),
            RecordType::A,
        ));
        let mut upstream = Message::new(99, MessageType::Response, OpCode::Query);
        upstream.add_query(request.queries[0].clone());
        upstream.add_answer(Record::from_rdata(
            Name::from_ascii("game.example").unwrap(),
            30,
            RData::A(A::new(203, 0, 113, 7)),
        ));

        let response = Message::from_vec(&response_for_query(&request, upstream).unwrap()).unwrap();

        assert_eq!(response.metadata.id, 41);
        assert_eq!(response.queries.len(), 1);
        assert_eq!(response.queries[0].name().to_ascii(), "game.example.");
        assert_eq!(response.answers.len(), 1);
    }
}
