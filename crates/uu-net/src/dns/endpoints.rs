use std::net::Ipv4Addr;

#[derive(Clone, Copy, Debug)]
pub struct DnsEndpoint {
    pub ip: Ipv4Addr,
    pub server_name: &'static str,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DnsTransport {
    Udp53,
    Dot,
    Doh,
}

pub(super) fn is_uu_domain(host: &str) -> bool {
    let host = host.trim().trim_end_matches('.').to_ascii_lowercase();
    host == "whoami.nie.netease.com"
        || host == "uu.netease.com"
        || host.ends_with(".uu.netease.com")
        || host == "uu.163.com"
        || host.ends_with(".uu.163.com")
}

pub(super) const DIRECT_DOH_ENDPOINTS: &[DnsEndpoint] = &[
    DnsEndpoint {
        ip: Ipv4Addr::new(223, 5, 5, 5),
        server_name: "dns.alidns.com",
    },
    DnsEndpoint {
        ip: Ipv4Addr::new(223, 6, 6, 6),
        server_name: "dns.alidns.com",
    },
    DnsEndpoint {
        ip: Ipv4Addr::new(119, 29, 29, 29),
        server_name: "doh.pub",
    },
];

pub const TUNNEL_DNS_ENDPOINTS: &[DnsEndpoint] = &[
    DnsEndpoint {
        ip: Ipv4Addr::new(1, 1, 1, 1),
        server_name: "cloudflare-dns.com",
    },
    DnsEndpoint {
        ip: Ipv4Addr::new(1, 0, 0, 1),
        server_name: "cloudflare-dns.com",
    },
    DnsEndpoint {
        ip: Ipv4Addr::new(8, 8, 8, 8),
        server_name: "dns.google",
    },
    DnsEndpoint {
        ip: Ipv4Addr::new(8, 8, 4, 4),
        server_name: "dns.google",
    },
];

#[cfg(test)]
mod tests {
    use super::{is_uu_domain, TUNNEL_DNS_ENDPOINTS};

    #[test]
    fn only_uu_control_names_use_direct_doh() {
        assert!(is_uu_domain("rglg.uu.netease.com"));
        assert!(is_uu_domain("api.uu.netease.com."));
        assert!(is_uu_domain("whoami.nie.netease.com"));
        assert!(is_uu_domain("api.uu.163.com"));
        assert!(!is_uu_domain("steamcommunity.com"));
        assert!(!is_uu_domain("example.uu.example.com"));
    }

    #[test]
    fn tunnel_dns_uses_cloudflare_and_google_ip_endpoints() {
        assert_eq!(TUNNEL_DNS_ENDPOINTS.len(), 4);
        assert_eq!(
            TUNNEL_DNS_ENDPOINTS[0].ip,
            std::net::Ipv4Addr::new(1, 1, 1, 1)
        );
        assert_eq!(
            TUNNEL_DNS_ENDPOINTS[2].ip,
            std::net::Ipv4Addr::new(8, 8, 8, 8)
        );
    }
}
