use std::io;
use std::sync::Arc;
use std::time::Duration;

use tokio::task::JoinSet;
use tokio::time::timeout;
use tokio_util::sync::CancellationToken;
use uu_proxy::Backend;
use uu_tun::{build_ip_stack_with_tcp_limit, run_packet_io, PacketDevice};

use super::dns::TunDnsCache;
use super::tcp::run_tcp_dispatcher_with_cache;
use super::udp::{run_udp_dispatcher_with_cache, DEFAULT_UDP_CONNECT_TIMEOUT};

const MAX_CONFIGURED_FLOWS: usize = 4096;
const TASK_SHUTDOWN_TIMEOUT: Duration = Duration::from_secs(2);

#[derive(Debug, Clone)]
pub struct TunDataPlaneConfig {
    pub mtu: u16,
    pub max_tcp_flows: usize,
    pub tcp_connect_timeout: Duration,
    pub max_udp_flows: usize,
    pub udp_connect_timeout: Duration,
    pub udp_idle_timeout: Duration,
}

impl Default for TunDataPlaneConfig {
    fn default() -> Self {
        Self {
            mtu: 1500,
            max_tcp_flows: 128,
            tcp_connect_timeout: Duration::from_secs(10),
            max_udp_flows: 1024,
            udp_connect_timeout: DEFAULT_UDP_CONNECT_TIMEOUT,
            udp_idle_timeout: Duration::from_secs(60),
        }
    }
}

impl TunDataPlaneConfig {
    fn validate(&self) -> io::Result<()> {
        if self.max_tcp_flows == 0
            || self.tcp_connect_timeout.is_zero()
            || self.max_udp_flows == 0
            || self.udp_connect_timeout.is_zero()
            || self.udp_idle_timeout.is_zero()
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "TUN flow limits and connection/idle timeouts must be greater than zero",
            ));
        }
        if self.max_udp_flows > MAX_CONFIGURED_FLOWS {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("TUN UDP flow limit cannot exceed {MAX_CONFIGURED_FLOWS}"),
            ));
        }
        Ok(())
    }
}

/// Runs the packet pumps, IP stack, and TCP/UDP relays as one cancellable unit.
/// Any component exiting ends the data plane so it cannot remain half active.
pub async fn run_tun_data_plane<D: PacketDevice + 'static>(
    device: D,
    backend: Arc<dyn Backend>,
    config: TunDataPlaneConfig,
    cancellation: CancellationToken,
) -> io::Result<()> {
    config.validate()?;
    let stack = build_ip_stack_with_tcp_limit(config.mtu, config.max_tcp_flows)?;
    let worker_cancellation = cancellation.child_token();
    let dns_cache = Arc::new(TunDnsCache::default());
    let mut tasks = JoinSet::new();

    let runner_cancellation = worker_cancellation.clone();
    tasks.spawn(async move {
        tokio::select! {
            _ = runner_cancellation.cancelled() => Ok(()),
            result = stack.runner => result,
        }
    });

    let packet_cancellation = worker_cancellation.clone();
    tasks.spawn(async move {
        tokio::select! {
            _ = packet_cancellation.cancelled() => Ok(()),
            result = run_packet_io(device, stack.packets) => result,
        }
    });

    let tcp_backend = backend.clone();
    tasks.spawn(run_tcp_dispatcher_with_cache(
        stack.tcp,
        tcp_backend,
        dns_cache.clone(),
        config.max_tcp_flows,
        config.tcp_connect_timeout,
        worker_cancellation.clone(),
    ));

    tasks.spawn(run_udp_dispatcher_with_cache(
        stack.udp,
        backend,
        dns_cache,
        config.max_udp_flows,
        config.udp_idle_timeout,
        config.udp_connect_timeout,
        worker_cancellation.clone(),
    ));

    let result = tokio::select! {
        _ = cancellation.cancelled() => Ok(()),
        joined = tasks.join_next() => match joined {
            Some(Ok(result)) => result,
            Some(Err(error)) => Err(io::Error::other(error)),
            None => Ok(()),
        },
    };

    worker_cancellation.cancel();
    if timeout(TASK_SHUTDOWN_TIMEOUT, async {
        while tasks.join_next().await.is_some() {}
    })
    .await
    .is_err()
    {
        tasks.abort_all();
        while tasks.join_next().await.is_some() {}
    }
    result
}

#[cfg(test)]
#[path = "data_plane_tests.rs"]
mod tests;
