use std::time::Duration;

use uu_channel::RawChannel;
use uu_proxy::{BoxStream, Endpoint, ProxyError};

use crate::policy::DomainDecision;

use super::dns::DnsService;
use super::{FallbackPolicy, LiveState, MAX_NODE_ATTEMPTS};

pub(super) async fn open_for_host(
    state: &LiveState,
    target: Endpoint,
    sni: Option<&str>,
    fallback_policy: FallbackPolicy,
) -> Result<BoxStream, ProxyError> {
    let routing = state.routing.load_full();
    let dns = DnsService::new(
        routing.policy.as_deref(),
        routing.tunneled_resolver.as_deref(),
    );
    let Some(policy) = routing.policy.as_deref() else {
        tracing::debug!(host = %target.host, port = target.port, "Opening direct fallback without Acc policy");
        return open_direct(&dns, &target).await;
    };
    let route_host = sni.unwrap_or(&target.host);
    let decision = policy.decision_for_target(route_host, &target.host, target.port);
    if matches!(decision, DomainDecision::Deny) {
        tracing::debug!(host = %target.host, sni = ?sni, port = target.port, "Blocked target by Acc policy");
        return Err(ProxyError::TargetNotAllowed);
    }
    if matches!(decision, DomainDecision::Redirect) {
        return Err(ProxyError::Unsupported(
            "Acc redirect rule is not supported by the TCP proxy backend".to_string(),
        ));
    }
    if matches!(decision, DomainDecision::Direct) {
        tracing::debug!(host = %target.host, sni = ?sni, port = target.port, "Opening direct fallback target");
        return open_direct(&dns, &target).await;
    }
    if routing.configs.is_empty() {
        if fallback_policy == FallbackPolicy::FailClosed {
            return Err(ProxyError::Unsupported(
                "no live UU TCP nodes are available for an accelerated target".to_string(),
            ));
        }
        tracing::debug!(host = %target.host, sni = ?sni, port = target.port, "Opening direct fallback without live nodes");
        return open_direct(&dns, &target).await;
    }
    let mapped = policy.mapped_address(route_host, target.port);
    let update_sni_target = if sni.is_some() {
        policy.update_sni_target(route_host, &target.host, target.port)
    } else {
        None
    };
    let update_sni_configured = update_sni_target.is_some();
    if let Some(update_sni) = update_sni_target.as_ref() {
        tracing::debug!(
            domain = %route_host,
            update_sni_rule_ip = %update_sni.rule_ip,
            update_sni_peer_ip = %update_sni.matched_ip,
            update_sni_port_offset = update_sni.port_offset,
            "Matched update-SNI domain"
        );
    }
    tracing::debug!(
        host = %target.host,
        sni = ?sni,
        port = target.port,
        mapped = ?mapped,
        update_sni_configured,
        configs = routing.configs.len(),
        "Opening live proxy target"
    );
    let host = mapped.unwrap_or_else(|| target.host.clone());
    let target_ip = if update_sni_target.is_none() {
        match dns
            .resolve_host(&host, target.port, DomainDecision::Accelerate)
            .await
        {
            Ok(addresses) => match addresses.into_iter().map(|address| address.ip()).next() {
                Some(address) => Some(address),
                None => {
                    let error = ProxyError::Io(std::io::Error::new(
                        std::io::ErrorKind::AddrNotAvailable,
                        "UU tunneled DNS returned no address",
                    ));
                    if fallback_policy == FallbackPolicy::AllowDirect {
                        tracing::debug!(host = %target.host, %error, "Tunneled DNS returned no address; opening direct fallback");
                        return open_direct(&dns, &target).await;
                    }
                    return Err(error);
                }
            },
            Err(error) => {
                let error = ProxyError::Io(error);
                if fallback_policy == FallbackPolicy::AllowDirect {
                    tracing::debug!(host = %target.host, %error, "Tunneled DNS failed; opening direct fallback");
                    return open_direct(&dns, &target).await;
                }
                return Err(error);
            }
        }
    } else {
        None
    };
    let mut last_error =
        ProxyError::Unsupported("no live UU TCP node could open the target".to_string());
    for config in routing.configs.iter().take(MAX_NODE_ATTEMPTS) {
        let result = if let Some(update_sni) = update_sni_target.as_ref() {
            RawChannel::open_update_sni(
                config,
                // Router-native FUN_005e71c8 replaces the rule-match result
                // with the first SNI peer before constructing the 55 55
                // header. The mapped rule IP is only the classifier input,
                // not the peer/AES-key IP.
                update_sni.matched_ip,
                route_host,
                target.port,
                update_sni.port_offset,
                update_sni.key,
            )
            .await
        } else {
            match target_ip {
                Some(target_ip) => RawChannel::open_resolved(config, target_ip, target.port).await,
                None => Err(uu_channel::ChannelError::NoAddress),
            }
        };
        match result {
            Ok(stream) => return Ok(Box::new(stream)),
            Err(error) => last_error = ProxyError::Upstream(Box::new(error)),
        }
    }
    tracing::warn!(
        host = %target.host,
        port = target.port,
        error = ?last_error,
        ?fallback_policy,
        "Live target failed"
    );
    if fallback_policy == FallbackPolicy::FailClosed {
        return Err(last_error);
    }
    open_direct(&dns, &target).await
}

async fn open_direct(dns: &DnsService<'_>, target: &Endpoint) -> Result<BoxStream, ProxyError> {
    let addresses = dns
        .resolve_host(&target.host, target.port, DomainDecision::Direct)
        .await
        .map_err(ProxyError::Io)?;
    let stream = uu_net::connect_tcp_addresses(addresses, Duration::from_secs(3))
        .await
        .map_err(ProxyError::Io)?;
    Ok(Box::new(stream))
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use rustuu_common::AccelerationPhase;
    use tokio::net::TcpListener;
    use uu_channel::{RawConfig, TcpChannelMode, TunneledResolver};
    use uu_proxy::Endpoint;

    use crate::policy::DomainPolicy;

    use super::super::{FallbackPolicy, LiveSessionSnapshot, LiveState};
    use super::open_for_host;
    use crate::policy::test_fixtures::{accelerated_policy, ACCELERATED_HOST};

    fn state(
        policy: DomainPolicy,
        configs: Vec<RawConfig>,
        tunneled_resolver: Option<Arc<TunneledResolver>>,
    ) -> LiveState {
        let state = LiveState::new(None);
        state.routing.store(Arc::new(LiveSessionSnapshot {
            configs: Arc::new(configs),
            tunneled_resolver,
            policy: Some(Arc::new(policy)),
            phase: AccelerationPhase::Idle,
            ..LiveSessionSnapshot::default()
        }));
        state
    }

    #[tokio::test]
    async fn accelerated_target_without_nodes_fails_closed() {
        let policy = accelerated_policy();
        assert!(matches!(
            policy.decision_for_target(ACCELERATED_HOST, ACCELERATED_HOST, 443),
            crate::policy::DomainDecision::Accelerate
        ));

        let result = open_for_host(
            &state(policy, Vec::new(), None),
            Endpoint {
                host: ACCELERATED_HOST.to_string(),
                port: 443,
            },
            None,
            FallbackPolicy::FailClosed,
        )
        .await;
        let error = match result {
            Err(error) => error,
            Ok(_) => panic!("an accelerated target without UU nodes must fail"),
        };

        assert!(error.to_string().contains("no live UU TCP nodes"));
    }

    #[tokio::test]
    async fn accelerated_target_without_dns_resolver_fails_closed() {
        let policy = accelerated_policy();
        let config = RawConfig {
            data_host: "127.0.0.1".to_string(),
            data_port: 1,
            tcp_channel_mode: TcpChannelMode::LegacyRaw,
            update_sni_port: None,
            session_id: 1,
            xor_key: 0,
            connect_timeout: std::time::Duration::from_secs(1),
            udp_over_tcp: None,
            udp_header_extend_size: None,
            udp_use_new_proto: None,
        };

        let result = open_for_host(
            &state(policy, vec![config], None),
            Endpoint {
                host: ACCELERATED_HOST.to_string(),
                port: 443,
            },
            None,
            FallbackPolicy::FailClosed,
        )
        .await;
        let error = match result {
            Err(error) => error,
            Ok(_) => panic!("an accelerated target without a UU resolver must fail"),
        };

        assert!(error
            .to_string()
            .contains("UU tunneled DNS resolver is unavailable"));
    }

    #[tokio::test]
    async fn direct_policy_still_connects_to_local_target_in_fail_closed_mode() {
        let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        let address = listener.local_addr().unwrap();
        let accept = tokio::spawn(async move { listener.accept().await.unwrap() });

        let stream = open_for_host(
            &state(DomainPolicy::default(), Vec::new(), None),
            Endpoint {
                host: address.ip().to_string(),
                port: address.port(),
            },
            None,
            FallbackPolicy::FailClosed,
        )
        .await
        .unwrap();
        drop(stream);

        accept.await.unwrap();
    }

    #[tokio::test]
    async fn accelerated_target_without_nodes_keeps_legacy_fallback_when_not_fail_closed() {
        let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        let address = listener.local_addr().unwrap();
        let accept = tokio::spawn(async move { listener.accept().await.unwrap() });
        let policy = accelerated_policy();

        let stream = open_for_host(
            &state(policy, Vec::new(), None),
            Endpoint {
                host: address.ip().to_string(),
                port: address.port(),
            },
            Some(ACCELERATED_HOST),
            FallbackPolicy::AllowDirect,
        )
        .await
        .unwrap();
        drop(stream);

        accept.await.unwrap();
    }
}
