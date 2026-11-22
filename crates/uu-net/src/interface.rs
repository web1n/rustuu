use std::collections::BTreeSet;
use std::io;
use std::net::Ipv4Addr;
use std::num::NonZeroU32;
use std::sync::{Arc, Mutex, OnceLock, RwLock};

use async_trait::async_trait;

#[async_trait]
pub trait EgressResolver: Send + Sync {
    async fn resolve_egress_v4(&self, destination: Ipv4Addr) -> io::Result<NonZeroU32>;
}

static EGRESS_RESOLVER: OnceLock<RwLock<Option<Arc<dyn EgressResolver>>>> = OnceLock::new();
pub(crate) static BOUND_EGRESS_INTERFACES: OnceLock<Mutex<BTreeSet<NonZeroU32>>> = OnceLock::new();

pub fn set_egress_resolver(resolver: Option<Arc<dyn EgressResolver>>) {
    *EGRESS_RESOLVER
        .get_or_init(|| RwLock::new(None))
        .write()
        .unwrap_or_else(|poison| poison.into_inner()) = resolver;
}

/// Installs the TUN resolver and snapshots unique interfaces selected before
/// installation, so routes exist for sockets that already bound to them.
pub fn install_egress_resolver_and_snapshot(resolver: Arc<dyn EgressResolver>) -> Vec<NonZeroU32> {
    let mut interfaces = BOUND_EGRESS_INTERFACES
        .get_or_init(|| Mutex::new(BTreeSet::new()))
        .lock()
        .unwrap_or_else(|poison| poison.into_inner());
    set_egress_resolver(Some(resolver));
    interfaces.retain(|index| crate::platform::interface_name(*index).is_ok());
    interfaces.iter().copied().collect()
}

pub fn clear_egress_resolver_if(resolver: &Arc<dyn EgressResolver>) -> bool {
    let mut current = EGRESS_RESOLVER
        .get_or_init(|| RwLock::new(None))
        .write()
        .unwrap_or_else(|poison| poison.into_inner());
    if current
        .as_ref()
        .is_some_and(|current| Arc::ptr_eq(current, resolver))
    {
        *current = None;
        true
    } else {
        false
    }
}

pub(crate) fn egress_resolver() -> Option<Arc<dyn EgressResolver>> {
    EGRESS_RESOLVER
        .get_or_init(|| RwLock::new(None))
        .read()
        .unwrap_or_else(|poison| poison.into_inner())
        .clone()
}

pub async fn egress_interface_v4(destination: Ipv4Addr) -> io::Result<Option<NonZeroU32>> {
    if let Some(resolver) = egress_resolver() {
        let interface = resolver.resolve_egress_v4(destination).await?;
        record_egress_interface(interface);
        return Ok(Some(interface));
    }

    let interface = crate::platform::current_egress_v4(destination).await?;
    let mut interfaces = BOUND_EGRESS_INTERFACES
        .get_or_init(|| Mutex::new(BTreeSet::new()))
        .lock()
        .unwrap_or_else(|poison| poison.into_inner());
    if let Some(resolver) = egress_resolver() {
        drop(interfaces);
        let interface = resolver.resolve_egress_v4(destination).await?;
        record_egress_interface(interface);
        return Ok(Some(interface));
    }
    if let Some(interface) = interface {
        interfaces.insert(interface);
    }
    Ok(interface)
}

pub(crate) fn record_egress_interface(interface_index: NonZeroU32) {
    BOUND_EGRESS_INTERFACES
        .get_or_init(|| Mutex::new(BTreeSet::new()))
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .insert(interface_index);
}
