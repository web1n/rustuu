use std::io;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::{Duration, Instant};

use futures::StreamExt;
use tokio::sync::mpsc;
use tokio::task::JoinSet;
use tokio::time::timeout;
use tokio_util::sync::CancellationToken;
use uu_proxy::{Backend, BoxUdpSession};
use uu_tun::netstack_smoltcp::udp::UdpSocket;
use uu_tun::{FlowTableConfigError, TunFlowKey, TunFlowProtocol, TunFlowTable, TunFlowTarget};

use super::dns::{resolve_query, TunDnsCache};

mod flow;
use flow::{run_udp_flow, run_udp_writer, UdpFlow, UdpOutbound, UdpReply};

const FLOW_QUEUE_CAPACITY: usize = 32;
const MAX_REPLY_QUEUE_CAPACITY: usize = 1024;
const MAX_PENDING_DNS_RESOLUTIONS: usize = 32;
pub(super) const DEFAULT_UDP_CONNECT_TIMEOUT: Duration = Duration::from_secs(10);

/// Drives UDP datagrams through one backend session per complete 5-tuple.
///
/// The dispatcher owns its bounded flow table and one packet writer. Replies
/// use the original TUN tuple even when a backend reports a mapped address.
#[cfg(test)]
pub(super) async fn run_udp_dispatcher(
    socket: UdpSocket,
    backend: Arc<dyn Backend>,
    max_flows: usize,
    idle_timeout: Duration,
    cancellation: CancellationToken,
) -> io::Result<()> {
    run_udp_dispatcher_with_cache(
        socket,
        backend,
        Arc::new(TunDnsCache::default()),
        max_flows,
        idle_timeout,
        DEFAULT_UDP_CONNECT_TIMEOUT,
        cancellation,
    )
    .await
}

pub(super) async fn run_udp_dispatcher_with_cache(
    socket: UdpSocket,
    backend: Arc<dyn Backend>,
    dns_cache: Arc<TunDnsCache>,
    max_flows: usize,
    idle_timeout: Duration,
    connect_timeout: Duration,
    cancellation: CancellationToken,
) -> io::Result<()> {
    let mut flows =
        TunFlowTable::<UdpFlow>::new(max_flows, idle_timeout).map_err(flow_table_error)?;
    let (mut packet_reader, packet_writer) = socket.split();
    let flow_cancellation = cancellation.child_token();
    let writer_cancellation = cancellation.child_token();
    let reply_capacity = max_flows
        .saturating_mul(4)
        .clamp(1, MAX_REPLY_QUEUE_CAPACITY);
    let (reply_sender, reply_receiver) = mpsc::channel(reply_capacity);
    let dispatch = UdpDispatch {
        backend: &backend,
        dns_cache: &dns_cache,
        max_flows,
        connect_timeout,
        reply_sender: &reply_sender,
        flow_cancellation: &flow_cancellation,
        cancellation: &cancellation,
    };
    let mut dns_tasks: JoinSet<DnsCompletion> = JoinSet::new();
    let mut writer_task = tokio::spawn(run_udp_writer(
        packet_writer,
        reply_receiver,
        writer_cancellation.clone(),
    ));
    let mut writer_task_joined = false;
    let mut cleanup = tokio::time::interval(idle_timeout.min(Duration::from_secs(1)));
    cleanup.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);

    let result = loop {
        tokio::select! {
            _ = cancellation.cancelled() => break Ok(()),
            result = &mut writer_task => {
                writer_task_joined = true;
                break match result {
                    Ok(result) => result,
                    Err(error) => Err(io::Error::other(error)),
                };
            }
            result = dns_tasks.join_next(), if !dns_tasks.is_empty() => {
                let completion = match result {
                    Some(Ok(completion)) => completion,
                    Some(Err(error)) => {
                        tracing::warn!(%error, "Selective DNS task failed");
                        continue;
                    }
                    None => continue,
                };
                match completion.result {
                    Ok(Some(response)) => {
                        dns_cache.observe_response(&response, completion.key);
                        let reply = UdpReply {
                            key: completion.key,
                            payload: response,
                            cancellation: flow_cancellation.clone(),
                        };
                        tokio::select! {
                            _ = cancellation.cancelled() => break Ok(()),
                            result = reply_sender.send(reply) => {
                                if result.is_err() {
                                    break Ok(());
                                }
                            }
                        }
                    }
                    Ok(None) => {
                        if !dispatch_datagram(
                            &mut flows,
                            &dispatch,
                            completion.key,
                            completion.payload,
                        )
                        .await
                        {
                            break Ok(());
                        }
                    }
                    Err(error) => {
                        tracing::warn!(
                            source = %completion.key.source,
                            destination = %completion.key.destination,
                            %error,
                            "Selective DNS resolution failed"
                        );
                    }
                }
            }
            _ = cleanup.tick() => {
                flows.expire_idle(Instant::now());
            }
            message = packet_reader.next() => {
                let Some((payload, source, destination)) = message else {
                    // 0.2.5 returns None for a malformed UDP packet without
                    // closing its channel. A short backoff also avoids a busy
                    // loop if the underlying channel is actually closed.
                    tokio::select! {
                        _ = cancellation.cancelled() => break Ok(()),
                        _ = tokio::time::sleep(Duration::from_millis(25)) => continue,
                    }
                };
                if payload.is_empty() {
                    tracing::debug!(%source, %destination, "Dropping zero-length UDP datagram unsupported by netstack-smoltcp 0.2.5 writer");
                    continue;
                }
                let key = TunFlowKey {
                    protocol: TunFlowProtocol::Udp,
                    source,
                    destination,
                };
                if destination.port() == 53 {
                    dns_cache.observe_query(&payload, key);
                    if dns_tasks.len() >= MAX_PENDING_DNS_RESOLUTIONS {
                        tracing::debug!(%source, %destination, "Dropping DNS query at configured resolution limit");
                        continue;
                    }
                    let task_backend = backend.clone();
                    dns_tasks.spawn(async move {
                        let result = resolve_query(task_backend.as_ref(), &payload).await;
                        DnsCompletion {
                            key,
                            payload,
                            result,
                        }
                    });
                    continue;
                }
                if !dispatch_datagram(
                    &mut flows,
                    &dispatch,
                    key,
                    payload,
                )
                .await
                {
                    break Ok(());
                }
            }
        }
    };

    flow_cancellation.cancel();
    writer_cancellation.cancel();
    dns_tasks.abort_all();
    while dns_tasks.join_next().await.is_some() {}
    drop(flows);
    drop(reply_sender);
    if !writer_task_joined {
        if !writer_task.is_finished() {
            writer_task.abort();
        }
        let _ = writer_task.await;
    }
    result
}

struct DnsCompletion {
    key: TunFlowKey,
    payload: Vec<u8>,
    result: Result<Option<Vec<u8>>, uu_proxy::ProxyError>,
}

struct UdpDispatch<'a> {
    backend: &'a Arc<dyn Backend>,
    dns_cache: &'a Arc<TunDnsCache>,
    max_flows: usize,
    connect_timeout: Duration,
    reply_sender: &'a mpsc::Sender<UdpReply>,
    flow_cancellation: &'a CancellationToken,
    cancellation: &'a CancellationToken,
}

async fn dispatch_datagram(
    flows: &mut TunFlowTable<UdpFlow>,
    dispatcher: &UdpDispatch<'_>,
    key: TunFlowKey,
    payload: Vec<u8>,
) -> bool {
    let datagram = make_udp_datagram(payload, key, dispatcher.dns_cache);
    let now = Instant::now();
    let datagram = match send_to_existing_flow(flows, key, datagram, now) {
        ExistingFlowDispatch::Forwarded => return true,
        ExistingFlowDispatch::NewFlow(datagram) => datagram,
    };
    if flows.len() >= dispatcher.max_flows {
        tracing::debug!(source = %key.source, destination = %key.destination, "Dropping UDP flow at configured flow limit");
        return true;
    }

    let session = match open_udp_session(
        dispatcher.backend,
        dispatcher.connect_timeout,
        dispatcher.cancellation,
        key.source,
        key.destination,
    )
    .await
    {
        UdpSessionOpen::Cancelled => return false,
        UdpSessionOpen::Unavailable => return true,
        UdpSessionOpen::Opened(session) => session,
    };
    let flow = spawn_udp_flow(
        key,
        session,
        dispatcher.dns_cache,
        dispatcher.reply_sender,
        dispatcher.flow_cancellation,
    );
    if flows.insert(key, flow, now).is_ok() {
        send_initial_datagram(flows, key, datagram, now);
    }
    true
}

enum ExistingFlowDispatch {
    Forwarded,
    NewFlow(UdpOutbound),
}

fn make_udp_datagram(payload: Vec<u8>, key: TunFlowKey, dns_cache: &TunDnsCache) -> UdpOutbound {
    UdpOutbound {
        payload,
        target: dns_cache.endpoint_for(key.destination.ip(), key.destination.port()),
    }
}

fn send_to_existing_flow(
    flows: &mut TunFlowTable<UdpFlow>,
    key: TunFlowKey,
    datagram: UdpOutbound,
    now: Instant,
) -> ExistingFlowDispatch {
    flows.expire_idle(now);
    let stale = flows
        .get_mut(&key, now)
        .is_some_and(|flow| flow.task.is_finished());
    if stale {
        drop(flows.remove(&key));
    }
    let Some(flow) = flows.get_mut(&key, now) else {
        return ExistingFlowDispatch::NewFlow(datagram);
    };
    if flow.outbound.try_send(datagram).is_err() {
        tracing::debug!(source = %key.source, destination = %key.destination, "Dropping UDP datagram at flow queue limit");
    }
    ExistingFlowDispatch::Forwarded
}

enum UdpSessionOpen {
    Cancelled,
    Unavailable,
    Opened(BoxUdpSession),
}

async fn open_udp_session(
    backend: &Arc<dyn Backend>,
    connect_timeout: Duration,
    cancellation: &CancellationToken,
    source: SocketAddr,
    destination: SocketAddr,
) -> UdpSessionOpen {
    tokio::select! {
        _ = cancellation.cancelled() => UdpSessionOpen::Cancelled,
        result = timeout(connect_timeout, backend.open_udp()) => match result {
            Ok(Ok(session)) => UdpSessionOpen::Opened(session),
            Ok(Err(error)) => {
                tracing::debug!(%source, %destination, error = %error, "Opening TUN UDP backend failed");
                UdpSessionOpen::Unavailable
            }
            Err(_) => {
                tracing::debug!(%source, %destination, "Opening TUN UDP backend timed out");
                UdpSessionOpen::Unavailable
            }
        }
    }
}

fn spawn_udp_flow(
    key: TunFlowKey,
    session: BoxUdpSession,
    dns_cache: &Arc<TunDnsCache>,
    reply_sender: &mpsc::Sender<flow::UdpReply>,
    flow_cancellation: &CancellationToken,
) -> UdpFlow {
    let flow_target = TunFlowTarget {
        original_ip: key.destination.ip(),
        port: key.destination.port(),
        hostname: None,
        sni: None,
    };
    let (outbound, outbound_receiver) = mpsc::channel(FLOW_QUEUE_CAPACITY);
    let cancellation = flow_cancellation.child_token();
    let task = tokio::spawn(run_udp_flow(
        key,
        session,
        flow_target,
        dns_cache.clone(),
        outbound_receiver,
        reply_sender.clone(),
        cancellation.clone(),
    ));
    UdpFlow {
        outbound,
        cancellation,
        task,
    }
}

fn send_initial_datagram(
    flows: &mut TunFlowTable<UdpFlow>,
    key: TunFlowKey,
    datagram: UdpOutbound,
    now: Instant,
) {
    if let Some(flow) = flows.get_mut(&key, now) {
        if flow.outbound.try_send(datagram).is_err() {
            tracing::debug!(source = %key.source, destination = %key.destination, "Dropping initial UDP datagram at flow queue limit");
        }
    }
}

fn flow_table_error(error: FlowTableConfigError) -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidInput,
        format!("invalid UDP flow table: {error:?}"),
    )
}

#[cfg(test)]
#[path = "udp_tests.rs"]
mod tests;
