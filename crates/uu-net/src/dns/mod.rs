mod domain;
mod endpoints;
mod hosts;
mod lookup;
mod resolver;

pub use domain::is_local_domain;
pub use endpoints::{DnsEndpoint, DnsTransport, TUNNEL_DNS_ENDPOINTS};
pub use hosts::{host_addresses, host_dns_response};
pub use lookup::{resolve_host, resolve_host_with};
pub use resolver::{build_dns_resolver, doh_resolver, DohResolver};
