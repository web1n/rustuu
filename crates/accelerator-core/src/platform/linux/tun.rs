use std::io;
use std::net::Ipv4Addr;
use std::sync::atomic::AtomicU8;
use std::sync::Arc;

use tokio::sync::{broadcast, Mutex};
use tokio::task::JoinHandle;
use tokio::time::timeout;
use tokio_util::sync::CancellationToken;
use uu_proxy::Backend;

use crate::events::AcceleratorEvent;
use crate::state::TunLifecycle;

const STOP_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(4);

use std::num::NonZeroU32;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex as StdMutex;
use uu_dataplane::{run_tun_data_plane, TunDataPlaneConfig};
use uu_tun::{TunConfig, TunDevice};

use crate::platform::LinuxRoutes;

pub const TUN_SUPPORTED: bool = true;

pub(crate) struct TunTunnel {
    routes: Arc<StdMutex<LinuxRoutes>>,
    resolver: Arc<dyn uu_net::EgressResolver>,
    routes_released: Arc<AtomicBool>,
    status: Arc<AtomicU8>,
    stop_requested: Arc<AtomicBool>,
    lifecycle_gate: Arc<Mutex<()>>,
    cancellation: CancellationToken,
    task: Option<JoinHandle<io::Result<()>>>,
}

impl TunTunnel {
    pub(crate) async fn start(
        backend: Arc<dyn Backend>,
        events: broadcast::Sender<AcceleratorEvent>,
        status: Arc<AtomicU8>,
    ) -> Result<Self, String> {
        const MTU: u16 = 1500;
        let device = TunDevice::create(TunConfig {
            mtu: MTU,
            ipv4: Some((Ipv4Addr::new(10, 255, 255, 1), 32)),
            ..TunConfig::default()
        })
        .map_err(|error| format!("cannot create Linux TUN device: {error}"))?;
        let tun_name = device
            .name()
            .map_err(|error| format!("cannot read Linux TUN interface name: {error}"))?;
        let routes = Arc::new(StdMutex::new(LinuxRoutes::new()));
        let routes_released = Arc::new(AtomicBool::new(false));
        let resolver: Arc<dyn uu_net::EgressResolver> = Arc::new(LinuxEgressResolver {
            routes: routes.clone(),
        });

        // Install the resolver before route capture. The snapshot covers UU
        // sockets that selected their physical interface before this point.
        let egress_interfaces = uu_net::install_egress_resolver_and_snapshot(resolver.clone());

        let cancellation = CancellationToken::new();
        let task_cancellation = cancellation.clone();
        let task_observer = cancellation.clone();
        let stop_requested = Arc::new(AtomicBool::new(false));
        let task_stop_requested = stop_requested.clone();
        let lifecycle_gate = Arc::new(Mutex::new(()));
        let task_lifecycle_gate = lifecycle_gate.clone();
        let task_routes = routes.clone();
        let task_resolver = resolver.clone();
        let task_routes_released = routes_released.clone();
        let task_status = status.clone();
        let task_events = events.clone();
        let (started, ready) = tokio::sync::oneshot::channel();
        let task = tokio::spawn(async move {
            let _ = started.send(());
            let result = run_tun_data_plane(
                device,
                backend,
                TunDataPlaneConfig {
                    mtu: MTU,
                    ..TunDataPlaneConfig::default()
                },
                task_cancellation,
            )
            .await;

            let _gate = task_lifecycle_gate.lock().await;
            if !task_observer.is_cancelled() && !task_stop_requested.load(Ordering::Acquire) {
                task_status.store(TunLifecycle::CleanupPending.as_u8(), Ordering::Release);
                let failure = match &result {
                    Err(error) => format!("TUN data plane failed: {error}"),
                    Ok(()) => "TUN data plane stopped unexpectedly".to_string(),
                };
                match release_routes(task_routes.clone()).await {
                    Ok(()) => {
                        task_routes_released.store(true, Ordering::Release);
                        uu_net::clear_egress_resolver_if(&task_resolver);
                        task_status.store(TunLifecycle::Failed.as_u8(), Ordering::Release);
                    }
                    Err(error) => {
                        let detail = format!("{failure}; route cleanup failed: {error}");
                        uu_net::clear_egress_resolver_if(&task_resolver);
                        task_status.store(TunLifecycle::Failed.as_u8(), Ordering::Release);
                        let _ = task_events.send(AcceleratorEvent::TunFailed(detail));
                        let _ = task_events.send(AcceleratorEvent::StatusChanged);
                        return result;
                    }
                }
                let _ = task_events.send(AcceleratorEvent::TunFailed(failure));
                let _ = task_events.send(AcceleratorEvent::StatusChanged);
            }
            result
        });

        if ready.await.is_err() {
            cancellation.cancel();
            uu_net::clear_egress_resolver_if(&resolver);
            return match release_routes(routes).await {
                Ok(()) => Err("TUN data-plane task stopped during startup".into()),
                Err(error) => Err(format!(
                    "TUN data-plane task stopped during startup; route cleanup failed: {error}"
                )),
            };
        }

        if let Err(error) = activate_routes(routes.clone(), tun_name, egress_interfaces).await {
            cancellation.cancel();
            let _ = task.await;
            match release_routes(routes.clone()).await {
                Ok(()) => {
                    routes_released.store(true, Ordering::Release);
                    uu_net::clear_egress_resolver_if(&resolver);
                    status.store(TunLifecycle::Failed.as_u8(), Ordering::Release);
                }
                Err(cleanup_error) => {
                    uu_net::clear_egress_resolver_if(&resolver);
                    status.store(TunLifecycle::Failed.as_u8(), Ordering::Release);
                    return Err(format!(
                        "cannot activate IPv4 TUN routes: {error}; cleanup failed: {cleanup_error}"
                    ));
                }
            }
            return Err(format!("cannot activate IPv4 TUN routes: {error}"));
        }

        if task.is_finished() {
            let result = task.await;
            if !routes_released.load(Ordering::Acquire) {
                match release_routes(routes.clone()).await {
                    Ok(()) => {
                        routes_released.store(true, Ordering::Release);
                        uu_net::clear_egress_resolver_if(&resolver);
                        status.store(TunLifecycle::Failed.as_u8(), Ordering::Release);
                    }
                    Err(error) => {
                        uu_net::clear_egress_resolver_if(&resolver);
                        status.store(TunLifecycle::Failed.as_u8(), Ordering::Release);
                        return Err(format!(
                            "TUN data plane failed during startup; route cleanup failed: {error}"
                        ));
                    }
                }
            }
            return Err(match result {
                Ok(Err(error)) => format!("TUN data plane failed during startup: {error}"),
                Ok(Ok(())) => "TUN data plane stopped during startup".into(),
                Err(error) => format!("TUN data-plane task failed during startup: {error}"),
            });
        }

        status.store(TunLifecycle::Active.as_u8(), Ordering::Release);
        Ok(Self {
            routes,
            resolver,
            routes_released,
            status,
            stop_requested,
            lifecycle_gate,
            cancellation,
            task: Some(task),
        })
    }

    pub(crate) async fn stop(&mut self) -> Result<(), String> {
        let gate = self.lifecycle_gate.lock().await;
        self.stop_requested.store(true, Ordering::Release);
        self.status
            .store(TunLifecycle::CleanupPending.as_u8(), Ordering::Release);
        self.cancellation.cancel();
        drop(gate);

        let mut stop_error = None;
        if let Some(mut task) = self.task.take() {
            match timeout(STOP_TIMEOUT, &mut task).await {
                Ok(Ok(Ok(()))) => {}
                Ok(Ok(Err(error))) => {
                    tracing::warn!(%error, "TUN data plane stopped with an error");
                    stop_error = Some(format!("TUN data plane stopped with an error: {error}"));
                }
                Ok(Err(error)) => {
                    tracing::warn!(%error, "TUN data-plane task failed");
                    stop_error = Some(format!("TUN data-plane task failed: {error}"));
                }
                Err(_) => {
                    task.abort();
                    let _ = task.await;
                    stop_error = Some("timed out stopping TUN data plane".into());
                }
            }
        }

        match timeout(STOP_TIMEOUT, release_routes(self.routes.clone())).await {
            Ok(Ok(())) => {
                self.routes_released.store(true, Ordering::Release);
                uu_net::clear_egress_resolver_if(&self.resolver);
                self.status.store(
                    if stop_error.is_some() {
                        TunLifecycle::Failed.as_u8()
                    } else {
                        TunLifecycle::Idle.as_u8()
                    },
                    Ordering::Release,
                );
                match stop_error {
                    Some(error) => Err(error),
                    None => Ok(()),
                }
            }
            Ok(Err(error)) => {
                uu_net::clear_egress_resolver_if(&self.resolver);
                self.status
                    .store(TunLifecycle::Failed.as_u8(), Ordering::Release);
                Err(match stop_error {
                    Some(stop_error) => {
                        format!("{stop_error}; cannot release IPv4 TUN routes: {error}")
                    }
                    None => format!("cannot release IPv4 TUN routes: {error}"),
                })
            }
            Err(_) => {
                uu_net::clear_egress_resolver_if(&self.resolver);
                self.status
                    .store(TunLifecycle::Failed.as_u8(), Ordering::Release);
                let cleanup_error = "timed out releasing IPv4 TUN routes";
                Err(match stop_error {
                    Some(stop_error) => format!("{stop_error}; {cleanup_error}"),
                    None => cleanup_error.into(),
                })
            }
        }
    }

    pub(crate) fn is_running(&self) -> bool {
        self.task.as_ref().is_some_and(|task| !task.is_finished())
    }

    pub(crate) fn cleanup_complete(&self) -> bool {
        self.routes_released.load(Ordering::Acquire)
    }
}

impl Drop for TunTunnel {
    fn drop(&mut self) {
        self.cancellation.cancel();
        if !self.routes_released.load(Ordering::Acquire) {
            tracing::error!("Linux TUN dropped before IPv4 routes were released");
        }
    }
}

struct LinuxEgressResolver {
    routes: Arc<StdMutex<LinuxRoutes>>,
}

#[async_trait::async_trait]
impl uu_net::EgressResolver for LinuxEgressResolver {
    async fn resolve_egress_v4(&self, destination: Ipv4Addr) -> io::Result<NonZeroU32> {
        let routes = self.routes.clone();
        let egress = tokio::task::spawn_blocking(move || {
            routes
                .lock()
                .map_err(|_| io::Error::other("Linux TUN route lock poisoned"))?
                .resolve_egress(destination)
        })
        .await
        .map_err(io::Error::other)??;
        NonZeroU32::new(egress.interface_index).ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                "Linux route returned interface 0",
            )
        })
    }
}

async fn activate_routes(
    routes: Arc<StdMutex<LinuxRoutes>>,
    tun_name: String,
    egress_interfaces: Vec<std::num::NonZeroU32>,
) -> io::Result<()> {
    tokio::task::spawn_blocking(move || {
        routes
            .lock()
            .map_err(|_| io::Error::other("Linux TUN route lock poisoned"))?
            .activate(&tun_name, &egress_interfaces)
    })
    .await
    .map_err(io::Error::other)?
}

async fn release_routes(routes: Arc<StdMutex<LinuxRoutes>>) -> io::Result<()> {
    tokio::task::spawn_blocking(move || {
        routes
            .lock()
            .map_err(|_| io::Error::other("Linux TUN route lock poisoned"))?
            .release()
    })
    .await
    .map_err(io::Error::other)?
}
