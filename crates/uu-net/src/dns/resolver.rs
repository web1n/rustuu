use std::future::Future;
use std::io;
use std::net::{IpAddr, SocketAddr};
use std::pin::Pin;
use std::sync::{Arc, OnceLock};

use hickory_resolver::config::{
    LookupIpStrategy, NameServerConfig, ResolveHosts, ResolverConfig, ResolverOpts,
};
use hickory_resolver::net::runtime::{
    iocompat::AsyncIoTokioAsStd, RuntimeProvider, TokioHandle, TokioTime,
};
use hickory_resolver::{ConnectionProvider, Resolver};
use reqwest::dns::{Addrs, Name, Resolve, Resolving};
use tokio::net::TcpStream;
use tokio::time::Duration;

use super::endpoints::{DnsEndpoint, DnsTransport, DIRECT_DOH_ENDPOINTS};

const DOH_QUERY_PATH: &str = "/dns-query";

static RESOLVER: OnceLock<Result<Arc<Resolver<DirectRuntimeProvider>>, String>> = OnceLock::new();

pub struct DohResolver;

pub fn doh_resolver() -> Arc<DohResolver> {
    Arc::new(DohResolver)
}

impl Resolve for DohResolver {
    fn resolve(&self, name: Name) -> Resolving {
        let host = name.as_str().to_string();
        Box::pin(async move {
            let addresses = super::lookup::resolve_host(&host, 0).await?;
            let addresses: Addrs = Box::new(addresses.into_iter());
            Ok(addresses)
        })
    }
}

pub(super) fn resolver() -> io::Result<Arc<Resolver<DirectRuntimeProvider>>> {
    RESOLVER
        .get_or_init(|| build_resolver().map_err(|error| error.to_string()))
        .clone()
        .map_err(io::Error::other)
}

fn build_resolver() -> Result<Arc<Resolver<DirectRuntimeProvider>>, hickory_resolver::net::NetError>
{
    let resolver = build_dns_resolver(
        DIRECT_DOH_ENDPOINTS,
        DnsTransport::Doh,
        DirectRuntimeProvider::default(),
    )?;
    Ok(Arc::new(resolver))
}

#[derive(Clone, Default)]
pub(super) struct DirectRuntimeProvider {
    handle: TokioHandle,
}

impl RuntimeProvider for DirectRuntimeProvider {
    type Handle = TokioHandle;
    type Timer = TokioTime;
    type Udp = tokio::net::UdpSocket;
    type Tcp = AsyncIoTokioAsStd<TcpStream>;

    fn create_handle(&self) -> Self::Handle {
        self.handle.clone()
    }

    fn connect_tcp(
        &self,
        server_addr: SocketAddr,
        _bind_addr: Option<SocketAddr>,
        wait_for: Option<Duration>,
    ) -> Pin<Box<dyn Send + Future<Output = Result<Self::Tcp, io::Error>>>> {
        Box::pin(async move {
            let stream = crate::platform::connect_tcp_address(
                server_addr,
                wait_for.unwrap_or(Duration::from_secs(5)),
            )
            .await?;
            Ok(AsyncIoTokioAsStd(stream))
        })
    }

    fn bind_udp(
        &self,
        local_addr: SocketAddr,
        server_addr: SocketAddr,
    ) -> Pin<Box<dyn Send + Future<Output = Result<Self::Udp, io::Error>>>> {
        Box::pin(crate::platform::bind_udp_socket_for(
            local_addr,
            server_addr,
        ))
    }
}

pub fn build_dns_resolver<P>(
    endpoints: &[DnsEndpoint],
    transport: DnsTransport,
    provider: P,
) -> Result<Resolver<P>, hickory_resolver::net::NetError>
where
    P: ConnectionProvider,
{
    let servers = endpoints
        .iter()
        .map(|endpoint| match transport {
            DnsTransport::Udp53 => NameServerConfig::udp(IpAddr::V4(endpoint.ip)),
            DnsTransport::Dot => NameServerConfig::tls(
                IpAddr::V4(endpoint.ip),
                Arc::<str>::from(endpoint.server_name),
            ),
            DnsTransport::Doh => NameServerConfig::https(
                IpAddr::V4(endpoint.ip),
                Arc::<str>::from(endpoint.server_name),
                Some(Arc::<str>::from(DOH_QUERY_PATH)),
            ),
        })
        .collect();
    build_resolver_with_servers(servers, provider)
}

fn build_resolver_with_servers<P>(
    servers: Vec<NameServerConfig>,
    provider: P,
) -> Result<Resolver<P>, hickory_resolver::net::NetError>
where
    P: ConnectionProvider,
{
    let config = ResolverConfig::from_parts(None, Vec::new(), servers);
    let mut options = ResolverOpts::default();
    options.cache_size = 1024;
    options.use_hosts_file = ResolveHosts::Never;
    options.ip_strategy = LookupIpStrategy::Ipv4Only;
    Resolver::builder_with_config(config, provider)
        .with_options(options)
        .build()
}
