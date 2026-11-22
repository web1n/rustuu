mod dns;
mod interface;
mod platform;
mod tcp;

pub use dns::{
    build_dns_resolver, doh_resolver, host_addresses, host_dns_response, is_local_domain,
    resolve_host, resolve_host_with, DnsEndpoint, DnsTransport, DohResolver, TUNNEL_DNS_ENDPOINTS,
};
pub use interface::{
    clear_egress_resolver_if, egress_interface_v4, install_egress_resolver_and_snapshot,
    set_egress_resolver, EgressResolver,
};
pub use platform::{bind_udp_socket_for, reqwest_client_for_url};
pub use tcp::{connect_tcp, connect_tcp_addresses};
