use std::io;
use std::net::{IpAddr, SocketAddr};

use hickory_resolver::{ConnectionProvider, Resolver};
use tokio::time::{timeout, Duration};

use super::domain::is_local_domain;
use super::endpoints::is_uu_domain;
use super::hosts::resolve_host_override;
use super::resolver::resolver;

const DNS_LOOKUP_TIMEOUT: Duration = Duration::from_secs(2);

pub async fn resolve_host(host: &str, port: u16) -> io::Result<Vec<SocketAddr>> {
    if let Ok(address) = host.parse::<IpAddr>() {
        return match address {
            IpAddr::V4(address) => Ok(vec![SocketAddr::new(address.into(), port)]),
            IpAddr::V6(_) => Err(io::Error::new(
                io::ErrorKind::AddrNotAvailable,
                "IPv6 is disabled",
            )),
        };
    }
    if let Some(addresses) = resolve_host_override(host, port) {
        return nonempty_addresses(addresses, "hosts file has no IPv4 address");
    }
    if is_local_domain(host) {
        return resolve_system_host(host, port).await;
    }
    if !is_uu_domain(host) {
        if crate::interface::egress_resolver().is_some() {
            return resolve_host_direct(host, port).await;
        }
        return resolve_system_host(host, port).await;
    }
    let resolver = resolver()?;
    resolve_host_with(&*resolver, host, port).await
}

async fn resolve_host_direct(host: &str, port: u16) -> io::Result<Vec<SocketAddr>> {
    let resolver = super::resolver::resolver()?;
    resolve_host_with(&*resolver, host, port).await
}

async fn resolve_system_host(host: &str, port: u16) -> io::Result<Vec<SocketAddr>> {
    let lookup = timeout(DNS_LOOKUP_TIMEOUT, tokio::net::lookup_host((host, port)))
        .await
        .map_err(|_| io::Error::new(io::ErrorKind::TimedOut, "system DNS lookup timed out"))??;
    let addresses: Vec<_> = lookup.filter(|address| address.is_ipv4()).collect();
    if addresses.is_empty() {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            "system DNS returned no IPv4 address",
        ));
    }
    tracing::debug!(host, port, addresses = ?addresses, "Resolved host with system resolver");
    Ok(addresses)
}

pub async fn resolve_host_with<P>(
    resolver: &Resolver<P>,
    host: &str,
    port: u16,
) -> io::Result<Vec<SocketAddr>>
where
    P: ConnectionProvider,
{
    if let Ok(address) = host.parse::<IpAddr>() {
        return match address {
            IpAddr::V4(address) => Ok(vec![SocketAddr::new(address.into(), port)]),
            IpAddr::V6(_) => Err(io::Error::new(
                io::ErrorKind::AddrNotAvailable,
                "IPv6 is disabled",
            )),
        };
    }
    if let Some(addresses) = resolve_host_override(host, port) {
        return nonempty_addresses(addresses, "hosts entry has no IPv4 address");
    }
    if is_local_domain(host) {
        return resolve_system_host(host, port).await;
    }
    let lookup = timeout(DNS_LOOKUP_TIMEOUT, resolver.lookup_ip(host))
        .await
        .map_err(|_| io::Error::new(io::ErrorKind::TimedOut, "DNS lookup timed out"))?
        .map_err(|error| io::Error::other(error.to_string()))?;
    let addresses: Vec<_> = lookup
        .iter()
        .filter_map(|address| match address {
            IpAddr::V4(address) => Some(SocketAddr::new(address.into(), port)),
            IpAddr::V6(_) => None,
        })
        .collect();
    if addresses.is_empty() {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            "DNS returned no address",
        ));
    }
    tracing::debug!(host, port, addresses = ?addresses, "Resolved host with configured DNS");
    Ok(addresses)
}

fn nonempty_addresses(
    addresses: Vec<SocketAddr>,
    message: &'static str,
) -> io::Result<Vec<SocketAddr>> {
    if addresses.is_empty() {
        return Err(io::Error::new(io::ErrorKind::AddrNotAvailable, message));
    }
    Ok(addresses)
}

#[cfg(test)]
mod tests {
    use std::net::{IpAddr, Ipv4Addr, SocketAddr};

    use super::resolve_host;

    #[tokio::test]
    async fn literal_ipv4_bypasses_dns_and_preserves_the_requested_port() {
        assert_eq!(
            resolve_host("192.0.2.9", 5353).await.unwrap(),
            vec![SocketAddr::new(
                IpAddr::V4(Ipv4Addr::new(192, 0, 2, 9)),
                5353
            )]
        );
    }

    #[tokio::test]
    async fn literal_ipv6_is_rejected_by_the_ipv4_only_resolver() {
        let error = resolve_host("2001:db8::1", 443).await.unwrap_err();
        assert_eq!(error.kind(), std::io::ErrorKind::AddrNotAvailable);
        assert_eq!(error.to_string(), "IPv6 is disabled");
    }

    #[tokio::test]
    async fn built_in_host_overrides_system_and_tunneled_dns() {
        assert_eq!(
            resolve_host("example.ruu", 443).await.unwrap(),
            vec![SocketAddr::new(
                IpAddr::V4(Ipv4Addr::new(11, 4, 5, 14)),
                443
            )]
        );
    }
}
