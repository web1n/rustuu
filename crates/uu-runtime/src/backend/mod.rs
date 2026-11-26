mod dns;
mod tcp;
mod udp;

use std::sync::atomic::{AtomicBool, AtomicU64};
use std::sync::Arc;

use arc_swap::ArcSwap;
use async_trait::async_trait;
use rustuu_common::AccelerationPhase;
use tokio::sync::{watch, RwLock};
use tokio_util::sync::CancellationToken;

use uu_channel::{RawConfig, TunneledResolver};
use uu_proxy::{Backend, BoxStream, BoxUdpSession, Endpoint, ProxyError};

use crate::policy::DomainPolicy;
use crate::udp_runtime::UdpRuntimeSlot;

pub(crate) const MAX_NODE_ATTEMPTS: usize = 4;

#[derive(Clone)]
pub(crate) struct LiveState {
    pub routing: Arc<ArcSwap<LiveSessionSnapshot>>,
    pub bound: Arc<RwLock<Option<bool>>>,
    pub connected: Arc<AtomicBool>,
    pub updates: watch::Sender<()>,
    pub udp_runtime: Arc<RwLock<Option<UdpRuntimeSlot>>>,
    pub udp_generation: Arc<AtomicU64>,
    pub session_cancel: CancellationToken,
}

#[derive(Clone, Default)]
pub(crate) struct LiveSessionSnapshot {
    pub configs: Arc<Vec<RawConfig>>,
    pub tunneled_resolver: Option<Arc<TunneledResolver>>,
    pub policy: Option<Arc<DomainPolicy>>,
    pub phase: AccelerationPhase,
    pub game: Option<String>,
    pub zone: Option<String>,
}

impl LiveState {
    pub(crate) fn new(bound: Option<bool>) -> Self {
        let (updates, _) = watch::channel(());
        Self {
            routing: Arc::new(ArcSwap::from_pointee(LiveSessionSnapshot::default())),
            bound: Arc::new(RwLock::new(bound)),
            connected: Arc::new(AtomicBool::new(true)),
            updates,
            udp_runtime: Arc::new(RwLock::new(None)),
            udp_generation: Arc::new(AtomicU64::new(0)),
            session_cancel: CancellationToken::new(),
        }
    }

    pub(crate) fn begin_acceleration(&self, game: Option<String>, zone: Option<String>) {
        self.routing.store(Arc::new(LiveSessionSnapshot {
            phase: AccelerationPhase::Starting,
            game,
            zone,
            ..LiveSessionSnapshot::default()
        }));
    }

    pub(crate) fn activate_acceleration(
        &self,
        configs: Vec<RawConfig>,
        tunneled_resolver: Option<Arc<TunneledResolver>>,
        policy: DomainPolicy,
        game: Option<String>,
        zone: Option<String>,
    ) {
        self.routing.store(Arc::new(LiveSessionSnapshot {
            configs: Arc::new(configs),
            tunneled_resolver,
            policy: Some(Arc::new(policy)),
            phase: AccelerationPhase::Active,
            game,
            zone,
        }));
    }

    pub(crate) fn clear_acceleration(&self) {
        self.routing.store(Arc::new(LiveSessionSnapshot::default()));
    }

    pub(crate) fn update_routing_policy(&self, policy: DomainPolicy) {
        let mut current = (*self.routing.load_full()).clone();
        current.policy = Some(Arc::new(policy));
        self.routing.store(Arc::new(current));
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum FallbackPolicy {
    AllowDirect,
    FailClosed,
}

pub(crate) struct LiveBackend {
    state: LiveState,
    fallback_policy: FallbackPolicy,
}

impl LiveBackend {
    pub(crate) fn new(state: LiveState) -> Self {
        Self {
            state,
            fallback_policy: FallbackPolicy::AllowDirect,
        }
    }

    pub(crate) fn for_tun(state: LiveState) -> Self {
        Self {
            state,
            fallback_policy: FallbackPolicy::FailClosed,
        }
    }
}

#[async_trait]
impl Backend for LiveBackend {
    async fn open(&self, target: Endpoint) -> Result<BoxStream, ProxyError> {
        tcp::open_for_host(&self.state, target, None, self.fallback_policy).await
    }

    async fn resolve_dns_query(&self, query: &[u8]) -> Result<Option<Vec<u8>>, ProxyError> {
        let routing = self.state.routing.load_full();
        let service = dns::DnsService::new(
            routing.policy.as_deref(),
            routing.tunneled_resolver.as_deref(),
        );
        match service.resolve_query(query).await? {
            dns::DnsQueryAction::Respond(response) => Ok(Some(response)),
            dns::DnsQueryAction::ForwardOriginal => Ok(None),
        }
    }

    async fn open_with_sni(
        &self,
        target: Endpoint,
        sni: Option<&str>,
    ) -> Result<BoxStream, ProxyError> {
        tcp::open_for_host(&self.state, target, sni, self.fallback_policy).await
    }

    fn supports_udp(&self) -> bool {
        true
    }

    async fn open_udp(&self) -> Result<BoxUdpSession, ProxyError> {
        udp::open(&self.state, self.fallback_policy).await
    }
}
