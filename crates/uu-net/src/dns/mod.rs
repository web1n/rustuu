mod domain;
mod endpoints;
mod hosts;

pub use domain::is_local_domain;
pub use endpoints::{DnsEndpoint, DnsTransport, TUNNEL_DNS_ENDPOINTS};
pub use hosts::{host_addresses, host_dns_response};
