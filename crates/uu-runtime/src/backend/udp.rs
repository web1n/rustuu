use async_trait::async_trait;
use std::io;
use std::net::IpAddr;
use std::sync::Arc;
use tokio::sync::Mutex;

use rustuu_common::AccelerationPhase;
use uu_channel::TunneledResolver;
use uu_proxy::{Backend, BoxUdpSession, DirectBackend, Endpoint, ProxyError, UdpSession};

use crate::backend::dns::DnsService;
use crate::policy::{DomainDecision, DomainPolicy};
use crate::udp_runtime::LiveUdpSession;

use super::{FallbackPolicy, LiveState};

pub(super) async fn open(
    state: &LiveState,
    fallback_policy: FallbackPolicy,
) -> Result<BoxUdpSession, ProxyError> {
    let routing = state.routing.load_full();
    let accelerating = routing.phase == AccelerationPhase::Active;
    if !accelerating && fallback_policy == FallbackPolicy::AllowDirect {
        return DirectBackend.open_udp().await;
    }
    if !accelerating && routing.policy.is_none() {
        return DirectBackend.open_udp().await;
    }
    if fallback_policy == FallbackPolicy::FailClosed && accelerating && routing.policy.is_none() {
        return Err(ProxyError::Unsupported(
            "Acc UDP routing policy is unavailable".to_string(),
        ));
    }

    let live_result = if accelerating {
        open_live(state, routing.clone()).await
    } else {
        Err(ProxyError::Unsupported(
            "Acc UDP acceleration is not active".to_string(),
        ))
    };
    let (live, policy, tunneled_resolver, unavailable_reason) = match live_result {
        Ok((live, policy, resolver)) => (Some(live), policy, resolver, None),
        Err(error) if fallback_policy == FallbackPolicy::FailClosed => {
            let Some(policy) = routing.policy.clone() else {
                return Err(error);
            };
            (
                None,
                policy,
                routing.tunneled_resolver.clone(),
                Some(error.to_string()),
            )
        }
        Err(error) => {
            tracing::debug!(error = %error, "Live UDP runtime unavailable; using direct UDP fallback");
            return DirectBackend.open_udp().await;
        }
    };
    let direct = DirectBackend.open_udp().await?;
    Ok(Box::new(PolicyUdpSession {
        live,
        direct,
        policy,
        tunneled_resolver,
        unavailable_reason,
        receive_buffers: Mutex::new(UdpReceiveBuffers::default()),
    }))
}

async fn open_live(
    state: &LiveState,
    routing: Arc<super::LiveSessionSnapshot>,
) -> Result<
    (
        LiveUdpSession,
        Arc<DomainPolicy>,
        Option<Arc<TunneledResolver>>,
    ),
    ProxyError,
> {
    let config = routing
        .configs
        .first()
        .cloned()
        .ok_or_else(|| ProxyError::Unsupported("no live Acc UDP node".to_string()))?;
    if let Some(reason) = config.udp_support_error() {
        return Err(ProxyError::Unsupported(reason.to_string()));
    }
    let resolver = routing.tunneled_resolver.clone();
    let slot = state.udp_runtime.read().await.clone().ok_or_else(|| {
        ProxyError::Unsupported("live Acc UDP runtime is unavailable".to_string())
    })?;
    let generation = state
        .udp_generation
        .load(std::sync::atomic::Ordering::Acquire);
    if slot.generation != generation || slot.manager.is_cancelled() {
        return Err(ProxyError::Unsupported(
            "live Acc UDP runtime generation is stale".to_string(),
        ));
    }
    let live = LiveUdpSession::new(slot.manager, config);
    let policy = routing
        .policy
        .clone()
        .unwrap_or_else(|| Arc::new(DomainPolicy::default()));
    Ok((live, policy, resolver))
}

struct PolicyUdpSession {
    live: Option<LiveUdpSession>,
    direct: BoxUdpSession,
    policy: Arc<DomainPolicy>,
    tunneled_resolver: Option<Arc<TunneledResolver>>,
    unavailable_reason: Option<String>,
    receive_buffers: Mutex<UdpReceiveBuffers>,
}

#[derive(Default)]
struct UdpReceiveBuffers {
    live: Vec<u8>,
    direct: Vec<u8>,
}

#[async_trait]
impl UdpSession for PolicyUdpSession {
    async fn send_to(
        &self,
        payload: &[u8],
        source_port: u16,
        target: &Endpoint,
    ) -> Result<(), ProxyError> {
        let dns = DnsService::new(Some(&self.policy), self.tunneled_resolver.as_deref());
        if self
            .policy
            .update_sni_target(&target.host, &target.host, target.port)
            .is_some()
        {
            return Err(ProxyError::Unsupported(
                "UDP update-SNI routing is not implemented".to_string(),
            ));
        }
        match self
            .policy
            .decision_for_target(&target.host, &target.host, target.port)
        {
            DomainDecision::Accelerate => {
                let mapped = self.policy.mapped_address(&target.host, target.port);
                let target = mapped.map_or_else(
                    || target.clone(),
                    |host| Endpoint {
                        host,
                        port: target.port,
                    },
                );
                let Some(live) = self.live.as_ref() else {
                    return Err(ProxyError::Unsupported(format!(
                        "cannot accelerate UDP target {}:{} without a live Acc runtime: {}",
                        target.host,
                        target.port,
                        self.unavailable_reason
                            .as_deref()
                            .unwrap_or("runtime is unavailable")
                    )));
                };
                let addresses = dns
                    .resolve_host(&target.host, target.port, DomainDecision::Accelerate)
                    .await
                    .map_err(ProxyError::Io)?;
                let address = addresses
                    .into_iter()
                    .find_map(|address| match address.ip() {
                        IpAddr::V4(ip) => Some(ip),
                        IpAddr::V6(_) => None,
                    })
                    .ok_or_else(|| {
                        ProxyError::Unsupported(
                            "UU tunneled DNS returned no IPv4 UDP target".to_string(),
                        )
                    })?;
                let resolved = Endpoint {
                    host: address.to_string(),
                    port: target.port,
                };
                live.send_to(payload, source_port, &resolved).await
            }
            DomainDecision::Direct => {
                let addresses = dns
                    .resolve_host(&target.host, target.port, DomainDecision::Direct)
                    .await
                    .map_err(ProxyError::Io)?;
                send_direct_to_addresses(
                    self.direct.as_ref(),
                    payload,
                    source_port,
                    target.port,
                    addresses,
                )
                .await
            }
            DomainDecision::Deny => Err(ProxyError::TargetNotAllowed),
            DomainDecision::Redirect => Err(ProxyError::Unsupported(
                "Acc redirect rule is not supported by the UDP backend".to_string(),
            )),
        }
    }

    async fn recv_from(&self, payload: &mut [u8]) -> Result<(usize, Endpoint), ProxyError> {
        let Some(live) = self.live.as_ref() else {
            return self.direct.recv_from(payload).await;
        };

        let mut buffers = self.receive_buffers.lock().await;
        buffers.live.resize(payload.len(), 0);
        buffers.direct.resize(payload.len(), 0);
        let UdpReceiveBuffers {
            live: live_buffer,
            direct: direct_buffer,
        } = &mut *buffers;
        tokio::select! {
            result = live.recv_from(live_buffer) => {
                copy_udp_response(result, live_buffer, payload)
            }
            result = self.direct.recv_from(direct_buffer) => {
                copy_udp_response(result, direct_buffer, payload)
            }
        }
    }
}

async fn send_direct_to_addresses(
    session: &dyn UdpSession,
    payload: &[u8],
    source_port: u16,
    port: u16,
    addresses: Vec<std::net::SocketAddr>,
) -> Result<(), ProxyError> {
    let mut last_error = None;
    for address in addresses {
        let IpAddr::V4(ip) = address.ip() else {
            continue;
        };
        let target = Endpoint {
            host: ip.to_string(),
            port,
        };
        match session.send_to(payload, source_port, &target).await {
            Ok(()) => return Ok(()),
            Err(ProxyError::Io(error)) => last_error = Some(error),
            Err(error) => return Err(error),
        }
    }
    Err(ProxyError::Io(last_error.unwrap_or_else(|| {
        io::Error::new(
            io::ErrorKind::AddrNotAvailable,
            "DNS returned no usable IPv4 UDP address",
        )
    })))
}

fn copy_udp_response(
    result: Result<(usize, Endpoint), ProxyError>,
    source_buffer: &[u8],
    destination: &mut [u8],
) -> Result<(usize, Endpoint), ProxyError> {
    let (size, source) = result?;
    destination[..size].copy_from_slice(&source_buffer[..size]);
    Ok((size, source))
}
