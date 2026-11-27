use std::sync::{Arc, Mutex};

use rustuu_accelerator_core::AcceleratorSnapshot;
use rustuu_common::{AccelerationPhase, ProxyInfo};
use sysproxy::Sysproxy;

const CONTROL_PROXY_BYPASS: &[&str] = &[
    "localhost",
    "*.local",
    "127.0.0.1",
    "::1",
    "*.uu.netease.com",
    "whoami.nie.netease.com",
    "*.uu.163.com",
];

#[derive(Debug, Clone, PartialEq, Eq)]
struct ProxyTarget {
    host: String,
    port: u16,
}

pub(crate) struct SystemProxyManager {
    auto: bool,
    applied: Mutex<Option<ProxyTarget>>,
}

impl SystemProxyManager {
    pub(crate) fn new(auto: bool) -> Arc<Self> {
        Arc::new(Self {
            auto,
            applied: Mutex::new(None),
        })
    }

    pub(crate) async fn sync_automatic(
        self: &Arc<Self>,
        snapshot: AcceleratorSnapshot,
        proxy: Option<ProxyInfo>,
    ) -> Result<bool, String> {
        if !self.auto || snapshot.phase == AccelerationPhase::Starting {
            return Ok(false);
        }
        let target = if snapshot.phase == AccelerationPhase::Active {
            let Some(proxy) = proxy else {
                return Ok(false);
            };
            Some(ProxyTarget {
                host: proxy.host,
                port: proxy.port,
            })
        } else {
            None
        };
        self.apply(target).await
    }

    pub(crate) async fn disable(self: &Arc<Self>) -> Result<bool, String> {
        self.apply(None).await
    }

    async fn apply(self: &Arc<Self>, target: Option<ProxyTarget>) -> Result<bool, String> {
        let manager = Arc::clone(self);
        tokio::task::spawn_blocking(move || manager.apply_blocking(target))
            .await
            .map_err(|error| format!("system proxy task failed: {error}"))?
    }

    fn apply_blocking(&self, target: Option<ProxyTarget>) -> Result<bool, String> {
        let started_at = std::time::Instant::now();
        let mut applied = self
            .applied
            .lock()
            .map_err(|_| "system proxy state lock poisoned".to_string())?;
        if *applied == target {
            return Ok(false);
        }

        match target.as_ref() {
            Some(target) => Sysproxy {
                enable: true,
                host: target.host.clone(),
                port: target.port,
                bypass: CONTROL_PROXY_BYPASS.join(","),
            }
            .set_system_proxy()
            .map_err(|error| error.to_string())?,
            None => disabled_proxy()
                .set_system_proxy()
                .map_err(|error| error.to_string())?,
        }

        *applied = target.clone();
        if let Some(target) = target.as_ref() {
            tracing::info!(
                host = %target.host,
                port = target.port,
                elapsed_ms = started_at.elapsed().as_millis() as u64,
                "System proxy enabled"
            );
        } else {
            tracing::info!(
                elapsed_ms = started_at.elapsed().as_millis() as u64,
                "System proxy disabled"
            );
        }
        Ok(true)
    }
}

fn disabled_proxy() -> Sysproxy {
    Sysproxy {
        enable: false,
        host: String::new(),
        port: 0,
        bypass: String::new(),
    }
}
