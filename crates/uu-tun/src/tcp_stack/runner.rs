use std::collections::HashMap;
use std::io;
use std::net::{IpAddr, SocketAddr};
use std::sync::atomic::AtomicBool;
use std::sync::Arc;
use std::time::Duration as StdDuration;

use smoltcp::iface::{Interface, SocketHandle, SocketSet, SocketStorage};
use smoltcp::socket::tcp::{
    Socket as TcpSocket, SocketBuffer as TcpSocketBuffer, State as TcpState,
};
use smoltcp::time::{Duration, Instant};
use smoltcp::wire::{IpProtocol, IpVersion, Ipv4Packet, Ipv6Packet, TcpPacket};
use tokio::sync::mpsc::{self, Receiver, Sender};
use tokio::sync::Notify;
use tokio_util::sync::PollSender;

use super::device::TcpVirtualDevice;
use super::stream::{TcpStream, WriteProgress};
use super::{MAX_POLL_DELAY, TCP_CHANNEL_CHUNKS, TCP_SOCKET_BUFFER_SIZE, TCP_SOCKET_TIMEOUT};
mod connection;
use connection::poll_connections;

pub(super) async fn run_tcp_stack(
    mut device: TcpVirtualDevice,
    mut interface: Interface,
    mut ingress: Receiver<Vec<u8>>,
    accepted: Sender<(TcpStream, SocketAddr, SocketAddr)>,
    max_connections: usize,
    notify: Arc<Notify>,
) -> io::Result<()> {
    let mut storage = std::iter::repeat_with(SocketStorage::default)
        .take(max_connections)
        .collect::<Vec<_>>();
    let mut sockets = SocketSet::new(storage.as_mut_slice());
    let mut connections = HashMap::<SocketHandle, TcpConnection>::new();
    let mut flows = HashMap::<TcpFlow, SocketHandle>::new();

    loop {
        if device.pending_packet.is_none() {
            match ingress.try_recv() {
                Ok(packet) => {
                    if !prepare_tcp_flow(
                        &packet,
                        &mut sockets,
                        &mut connections,
                        &mut flows,
                        max_connections,
                        &notify,
                    )? {
                        continue;
                    }
                    device.pending_packet = Some(packet);
                }
                Err(mpsc::error::TryRecvError::Disconnected) => return Ok(()),
                Err(mpsc::error::TryRecvError::Empty) => {}
            }
        }

        let now = Instant::now();
        interface.poll(now, &mut device, &mut sockets);
        poll_connections(&mut sockets, &mut connections, &accepted);
        interface.poll(Instant::now(), &mut device, &mut sockets);
        remove_closed_connections(&mut sockets, &mut connections, &mut flows);

        let delay = interface
            .poll_delay(Instant::now(), &sockets)
            .map(|delay| StdDuration::from_micros(delay.total_micros().max(1)).min(MAX_POLL_DELAY))
            .unwrap_or(MAX_POLL_DELAY);
        tokio::select! {
            packet = ingress.recv(), if device.pending_packet.is_none() => match packet {
                Some(packet) => {
                    if prepare_tcp_flow(
                        &packet,
                        &mut sockets,
                        &mut connections,
                        &mut flows,
                        max_connections,
                        &notify,
                    )? {
                        device.pending_packet = Some(packet);
                    }
                }
                None => return Ok(()),
            },
            _ = notify.notified() => {},
            _ = tokio::time::sleep(delay) => {},
        }
    }
}

#[derive(Clone, Copy, Hash, PartialEq, Eq)]
struct TcpFlow {
    source: SocketAddr,
    destination: SocketAddr,
}

fn prepare_tcp_flow(
    packet: &[u8],
    sockets: &mut SocketSet<'_>,
    connections: &mut HashMap<SocketHandle, TcpConnection>,
    flows: &mut HashMap<TcpFlow, SocketHandle>,
    max_connections: usize,
    notify: &Arc<Notify>,
) -> io::Result<bool> {
    let Some((flow, syn, ack)) = tcp_packet_flow(packet) else {
        return Ok(true);
    };
    if !syn || ack || flows.contains_key(&flow) {
        return Ok(true);
    }
    if connections.len() >= max_connections {
        return Ok(false);
    }

    let mut socket = TcpSocket::new(
        TcpSocketBuffer::new(vec![0; TCP_SOCKET_BUFFER_SIZE]),
        TcpSocketBuffer::new(vec![0; TCP_SOCKET_BUFFER_SIZE]),
    );
    socket.set_keep_alive(Some(Duration::from_secs(28)));
    socket.set_timeout(Some(Duration::from_micros(
        TCP_SOCKET_TIMEOUT.as_micros() as u64
    )));
    if socket.listen(flow.destination).is_err() {
        return Ok(false);
    }

    let handle = sockets.add(socket);
    let (stream, connection) = TcpConnection::new(flow, notify.clone());
    connections.insert(handle, connection.with_pending_stream(stream));
    flows.insert(flow, handle);
    Ok(true)
}

fn tcp_packet_flow(packet: &[u8]) -> Option<(TcpFlow, bool, bool)> {
    let version = IpVersion::of_packet(packet).ok()?;
    let (source, destination, protocol, transport) = match version {
        IpVersion::Ipv4 => {
            let ip = Ipv4Packet::new_checked(packet).ok()?;
            (
                IpAddr::V4(ip.src_addr()),
                IpAddr::V4(ip.dst_addr()),
                ip.next_header(),
                ip.payload(),
            )
        }
        IpVersion::Ipv6 => {
            let ip = Ipv6Packet::new_checked(packet).ok()?;
            (
                IpAddr::V6(ip.src_addr()),
                IpAddr::V6(ip.dst_addr()),
                ip.next_header(),
                ip.payload(),
            )
        }
    };
    if protocol != IpProtocol::Tcp {
        return None;
    }
    let tcp = TcpPacket::new_checked(transport).ok()?;
    Some((
        TcpFlow {
            source: SocketAddr::new(source, tcp.src_port()),
            destination: SocketAddr::new(destination, tcp.dst_port()),
        },
        tcp.syn(),
        tcp.ack(),
    ))
}

fn remove_closed_connections(
    sockets: &mut SocketSet<'_>,
    connections: &mut HashMap<SocketHandle, TcpConnection>,
    flows: &mut HashMap<TcpFlow, SocketHandle>,
) {
    let closed = connections
        .keys()
        .filter_map(|handle| {
            (sockets.get::<TcpSocket>(*handle).state() == TcpState::Closed).then_some(*handle)
        })
        .collect::<Vec<_>>();
    for handle in closed {
        if let Some(connection) = connections.remove(&handle) {
            flows.remove(&connection.flow);
        }
        sockets.remove(handle);
    }
}

struct TcpConnection {
    flow: TcpFlow,
    pending_stream: Option<TcpStream>,
    incoming: Option<Sender<Vec<u8>>>,
    outgoing: Receiver<Vec<u8>>,
    pending_write: Option<(Vec<u8>, usize)>,
    progress: Arc<WriteProgress>,
    cancelled: Arc<AtomicBool>,
    accepted: bool,
    send_closed: bool,
}

impl TcpConnection {
    fn new(flow: TcpFlow, notify: Arc<Notify>) -> (TcpStream, Self) {
        let (incoming, read_stream) = mpsc::channel(TCP_CHANNEL_CHUNKS);
        let (write_stream, outgoing) = mpsc::channel(TCP_CHANNEL_CHUNKS);
        let progress = Arc::new(WriteProgress::default());
        let cancelled = Arc::new(AtomicBool::new(false));
        (
            TcpStream {
                incoming: read_stream,
                read_buffer: Vec::new(),
                read_offset: 0,
                outgoing: Some(PollSender::new(write_stream)),
                progress: progress.clone(),
                cancelled: cancelled.clone(),
                notify: notify.clone(),
            },
            Self {
                flow,
                pending_stream: None,
                incoming: Some(incoming),
                outgoing,
                pending_write: None,
                progress,
                cancelled,
                accepted: false,
                send_closed: false,
            },
        )
    }

    fn with_pending_stream(mut self, stream: TcpStream) -> Self {
        self.pending_stream = Some(stream);
        self
    }
}
