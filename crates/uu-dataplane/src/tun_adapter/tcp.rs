use std::io;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use futures::StreamExt;
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::sync::Semaphore;
use tokio::task::JoinSet;
use tokio_util::sync::CancellationToken;
use uu_proxy::{inspect_client_stream, Backend, ProxyError};
use uu_tun::{TcpListener, TunFlowKey, TunFlowProtocol};

use super::dns::{relay_dns_tcp_flow, TunDnsCache};

#[cfg(test)]
const DEFAULT_TCP_CONNECT_TIMEOUT: Duration = Duration::from_secs(10);

/// Inspects an accepted TUN TCP stream for TLS SNI and relays it to the
/// existing project backend, preserving its routing policy.
#[cfg(test)]
pub(super) async fn relay_tcp_flow<S>(
    client: S,
    target: SocketAddr,
    backend: Arc<dyn Backend>,
) -> Result<(), ProxyError>
where
    S: AsyncRead + AsyncWrite + Unpin + Send,
{
    relay_tcp_flow_with_cache(
        client,
        target,
        TunFlowKey {
            protocol: TunFlowProtocol::Tcp,
            source: unspecified_peer(target),
            destination: target,
        },
        backend,
        Arc::new(TunDnsCache::default()),
        DEFAULT_TCP_CONNECT_TIMEOUT,
    )
    .await
}

#[cfg(test)]
fn unspecified_peer(target: SocketAddr) -> SocketAddr {
    match target {
        SocketAddr::V4(_) => SocketAddr::from(([0, 0, 0, 0], 0)),
        SocketAddr::V6(_) => SocketAddr::from(([0u16; 8], 0)),
    }
}

async fn relay_tcp_flow_with_cache<S>(
    client: S,
    target: SocketAddr,
    flow: TunFlowKey,
    backend: Arc<dyn Backend>,
    dns_cache: Arc<TunDnsCache>,
    connect_timeout: Duration,
) -> Result<(), ProxyError>
where
    S: AsyncRead + AsyncWrite + Unpin + Send,
{
    if target.port() == 53 {
        return relay_dns_tcp_flow(client, target, flow, backend, dns_cache, connect_timeout).await;
    }

    let endpoint = dns_cache.endpoint_for(target.ip(), target.port());
    let (mut client, sni) = inspect_client_stream(client).await?;
    let mut upstream = tokio::time::timeout(
        connect_timeout,
        backend.open_with_sni(endpoint, sni.as_deref()),
    )
    .await
    .map_err(|_| tcp_connect_timeout_error())??;
    tokio::io::copy_bidirectional(&mut client, &mut upstream).await?;
    Ok(())
}

fn tcp_connect_timeout_error() -> ProxyError {
    ProxyError::Io(io::Error::new(
        io::ErrorKind::TimedOut,
        "TUN TCP upstream connection timed out",
    ))
}

/// Drains the netstack TCP listener and relays accepted flows with a hard
/// concurrency limit. Dropping streams above the limit makes netstack close
/// those connections instead of creating unbounded backend tasks.
pub(super) async fn run_tcp_dispatcher_with_cache(
    mut listener: TcpListener,
    backend: Arc<dyn Backend>,
    dns_cache: Arc<TunDnsCache>,
    max_flows: usize,
    connect_timeout: Duration,
    cancellation: CancellationToken,
) -> io::Result<()> {
    if max_flows == 0 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "TCP flow limit must be greater than zero",
        ));
    }

    let permits = Arc::new(Semaphore::new(max_flows));
    let worker_cancellation = cancellation.child_token();
    let mut workers = JoinSet::new();

    let result = loop {
        tokio::select! {
            _ = cancellation.cancelled() => break Ok(()),
            joined = workers.join_next(), if !workers.is_empty() => {
                if let Some(Err(error)) = joined {
                    tracing::debug!(error = %error, "TUN TCP relay worker failed");
                }
            }
            flow = listener.next() => {
                let Some((stream, source, target)) = flow else {
                    break Ok(());
                };
                let Ok(permit) = permits.clone().try_acquire_owned() else {
                    tracing::debug!(%target, "Dropping TUN TCP flow at configured concurrency limit");
                    drop(stream);
                    continue;
                };

                let backend = backend.clone();
                let dns_cache = dns_cache.clone();
                let worker_cancellation = worker_cancellation.clone();
                let flow = TunFlowKey {
                    protocol: TunFlowProtocol::Tcp,
                    source,
                    destination: target,
                };
                workers.spawn(async move {
                    let _permit = permit;
                    tokio::select! {
                        _ = worker_cancellation.cancelled() => {},
                        result = relay_tcp_flow_with_cache(stream, target, flow, backend, dns_cache, connect_timeout) => {
                            if let Err(error) = result {
                                tracing::debug!(%target, error = %error, "TUN TCP flow ended");
                            }
                        }
                    }
                });
            }
        }
    };

    worker_cancellation.cancel();
    workers.abort_all();
    while workers.join_next().await.is_some() {}
    result
}

#[cfg(test)]
#[path = "tcp_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "tcp_stack_tests/mod.rs"]
mod stack_tests;
