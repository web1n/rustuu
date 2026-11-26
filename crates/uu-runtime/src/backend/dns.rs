use std::io;
use std::net::SocketAddr;
use std::time::Duration;

use hickory_resolver::proto::op::{Message, MessageType, OpCode, ResponseCode};
use hickory_resolver::proto::rr::DNSClass;
use tokio::time::timeout;
use uu_channel::TunneledResolver;
use uu_proxy::ProxyError;

use crate::policy::{DomainDecision, DomainPolicy};

const DNS_LOOKUP_TIMEOUT: Duration = Duration::from_secs(2);

pub(super) enum DnsQueryAction {
    Respond(Vec<u8>),
    ForwardOriginal,
}

/// Selects the existing resolver for runtime hostname lookups and TUN DNS
/// messages. TUN pass-through remains an explicit outcome because it carries
/// a client-selected upstream that does not exist for proxy target lookups.
pub(super) struct DnsService<'a> {
    policy: Option<&'a DomainPolicy>,
    tunneled_resolver: Option<&'a TunneledResolver>,
}

impl<'a> DnsService<'a> {
    pub(super) fn new(
        policy: Option<&'a DomainPolicy>,
        tunneled_resolver: Option<&'a TunneledResolver>,
    ) -> Self {
        Self {
            policy,
            tunneled_resolver,
        }
    }

    pub(super) async fn resolve_host(
        &self,
        host: &str,
        port: u16,
        decision: DomainDecision,
    ) -> io::Result<Vec<SocketAddr>> {
        if uu_net::is_local_domain(host) {
            return uu_net::resolve_host(host, port).await;
        }
        match decision {
            DomainDecision::Direct => uu_net::resolve_host(host, port).await,
            DomainDecision::Accelerate => {
                let resolver = self.tunneled_resolver.ok_or_else(|| {
                    io::Error::new(
                        io::ErrorKind::NotConnected,
                        "UU tunneled DNS resolver is unavailable",
                    )
                })?;
                resolver.resolve_host(host, port).await
            }
            DomainDecision::Deny => Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "domain is denied by the active routing policy",
            )),
            DomainDecision::Redirect => Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "domain redirect is not supported for hostname resolution",
            )),
        }
    }

    pub(super) async fn resolve_query(
        &self,
        query_bytes: &[u8],
    ) -> Result<DnsQueryAction, ProxyError> {
        let Ok(query) = Message::from_vec(query_bytes) else {
            return Ok(DnsQueryAction::ForwardOriginal);
        };
        if query.metadata.message_type != MessageType::Query
            || query.metadata.op_code != OpCode::Query
            || query.metadata.truncation
            || query.queries.len() != 1
            || query.queries[0].query_class() != DNSClass::IN
        {
            return Ok(DnsQueryAction::ForwardOriginal);
        }

        let hostname = query.queries[0].name().to_ascii();
        let should_tunnel = self
            .policy
            .is_some_and(|policy| policy.should_use_tunneled_dns(&hostname));
        if !should_tunnel {
            return Ok(DnsQueryAction::ForwardOriginal);
        }

        let response = match self.tunneled_resolver {
            Some(resolver) => {
                match timeout(DNS_LOOKUP_TIMEOUT, resolver.resolve_dns_query(query_bytes)).await {
                    Ok(Ok(response)) => response,
                    Ok(Err(error)) => {
                        tracing::warn!(%hostname, %error, "Trusted DNS lookup failed");
                        servfail_response(&query)?
                    }
                    Err(_) => {
                        tracing::warn!(%hostname, "Trusted DNS lookup timed out");
                        servfail_response(&query)?
                    }
                }
            }
            None => {
                tracing::warn!(%hostname, "Trusted DNS resolver is unavailable");
                servfail_response(&query)?
            }
        };

        Ok(DnsQueryAction::Respond(response))
    }
}

fn servfail_response(query: &Message) -> Result<Vec<u8>, ProxyError> {
    let mut response = Message::error_msg(
        query.metadata.id,
        query.metadata.op_code,
        ResponseCode::ServFail,
    );
    response.metadata.recursion_desired = query.metadata.recursion_desired;
    response.queries.clone_from(&query.queries);
    response.edns.clone_from(&query.edns);
    response
        .to_vec()
        .map_err(|error| ProxyError::Io(io::Error::other(error)))
}
