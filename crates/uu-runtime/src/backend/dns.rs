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

#[cfg(test)]
mod tests {
    use hickory_resolver::proto::op::{Message, MessageType, OpCode, Query, ResponseCode};
    use hickory_resolver::proto::rr::{Name, RecordType};

    use super::{DnsQueryAction, DnsService};
    use crate::policy::test_fixtures::{accelerated_policy, ACCELERATED_HOST};
    use crate::policy::DomainDecision;

    #[test]
    fn servfail_keeps_the_clients_transaction_id_and_question() {
        let mut query = Message::new(81, MessageType::Query, OpCode::Query);
        query.add_query(Query::query(
            Name::from_ascii("failed.example").unwrap(),
            RecordType::A,
        ));

        let response = Message::from_vec(&super::servfail_response(&query).unwrap()).unwrap();

        assert_eq!(response.metadata.id, 81);
        assert_eq!(response.metadata.response_code, ResponseCode::ServFail);
        assert_eq!(response.queries.len(), 1);
        assert_eq!(response.queries[0].name().to_ascii(), "failed.example.");
    }

    #[tokio::test]
    async fn direct_host_resolution_uses_the_shared_hosts_mapping() {
        let service = DnsService::new(None, None);

        let addresses = service
            .resolve_host("example.ruu", 443, DomainDecision::Direct)
            .await
            .unwrap();

        assert_eq!(addresses, vec!["11.4.5.14:443".parse().unwrap()]);
    }

    #[tokio::test]
    async fn a_tunneled_host_lookup_fails_without_falling_back_to_direct_dns() {
        let service = DnsService::new(None, None);

        let error = service
            .resolve_host("accelerated.example", 443, DomainDecision::Accelerate)
            .await
            .unwrap_err();

        assert_eq!(error.kind(), std::io::ErrorKind::NotConnected);
    }

    #[tokio::test]
    async fn unclassified_wire_queries_are_forwarded_to_the_original_dns() {
        let service = DnsService::new(None, None);
        let mut query = Message::new(82, MessageType::Query, OpCode::Query);
        query.add_query(Query::query(
            Name::from_ascii("ordinary.example").unwrap(),
            RecordType::A,
        ));

        let action = service
            .resolve_query(&query.to_vec().unwrap())
            .await
            .unwrap();

        assert!(matches!(action, DnsQueryAction::ForwardOriginal));
    }

    #[tokio::test]
    async fn local_wire_queries_forward_to_the_clients_dns() {
        let snapshot = uu_control::AccSnapshot::parse(&[]).unwrap();
        let policy = crate::policy::DomainPolicy::from_snapshot(&snapshot, None);
        let service = DnsService::new(Some(&policy), None);
        let mut query = Message::new(84, MessageType::Query, OpCode::Query);
        query.add_query(Query::query(
            Name::from_ascii("printer.local").unwrap(),
            RecordType::A,
        ));

        let action = service
            .resolve_query(&query.to_vec().unwrap())
            .await
            .unwrap();

        assert!(matches!(action, DnsQueryAction::ForwardOriginal));
    }

    #[tokio::test]
    async fn accelerated_wire_queries_return_servfail_when_tunnel_dns_is_unavailable() {
        let policy = accelerated_policy();
        let service = DnsService::new(Some(&policy), None);
        let mut query = Message::new(85, MessageType::Query, OpCode::Query);
        query.add_query(Query::query(
            Name::from_ascii(ACCELERATED_HOST).unwrap(),
            RecordType::A,
        ));

        let DnsQueryAction::Respond(response) = service
            .resolve_query(&query.to_vec().unwrap())
            .await
            .unwrap()
        else {
            panic!("accelerated DNS must not fall back to the original resolver");
        };

        assert_eq!(
            Message::from_vec(&response).unwrap().metadata.response_code,
            ResponseCode::ServFail
        );
    }
}
