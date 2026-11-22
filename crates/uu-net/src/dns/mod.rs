mod domain;
mod endpoints;

pub use domain::is_local_domain;
pub use endpoints::{DnsEndpoint, DnsTransport, TUNNEL_DNS_ENDPOINTS};
