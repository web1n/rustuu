mod device;
mod runner;
mod stream;

use std::future::Future;
use std::io;
use std::net::SocketAddr;
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};

use futures::Stream;
use tokio::sync::mpsc::{self, Receiver, Sender};
use tokio::sync::Notify;

use self::device::{create_interface, TcpVirtualDevice};
use self::runner::run_tcp_stack;
pub use self::stream::TcpStream;

const PACKET_QUEUE_DEPTH: usize = 256;
pub(super) const TCP_CHANNEL_CHUNKS: usize = 4;
pub(super) const TCP_CHANNEL_CHUNK_SIZE: usize = 16 * 1024;
pub(super) const TCP_SOCKET_BUFFER_SIZE: usize = 64 * 1024;
pub(super) const TCP_SOCKET_TIMEOUT: std::time::Duration =
    std::time::Duration::from_secs(2 * 60 * 60);
pub(super) const MAX_POLL_DELAY: std::time::Duration = std::time::Duration::from_millis(100);

pub const MAX_TCP_CONNECTIONS: usize = 1024;
pub type TcpRunner = Pin<Box<dyn Future<Output = io::Result<()>> + Send>>;

pub(super) struct TcpPacketIo {
    pub(super) ingress: Sender<Vec<u8>>,
    pub(super) egress: Receiver<Vec<u8>>,
    pub(super) notify: Arc<Notify>,
}

pub struct TcpListener {
    accepted: Receiver<(TcpStream, SocketAddr, SocketAddr)>,
    notify: Arc<Notify>,
}

impl Stream for TcpListener {
    type Item = (TcpStream, SocketAddr, SocketAddr);

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        match self.accepted.poll_recv(cx) {
            Poll::Ready(Some(flow)) => {
                self.notify.notify_one();
                Poll::Ready(Some(flow))
            }
            Poll::Ready(None) => Poll::Ready(None),
            Poll::Pending => Poll::Pending,
        }
    }
}

pub(super) fn build_tcp_stack(
    mtu: u16,
    max_connections: usize,
) -> io::Result<(TcpRunner, TcpListener, TcpPacketIo)> {
    if max_connections == 0 || max_connections > MAX_TCP_CONNECTIONS {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("TCP connection limit must be between 1 and {MAX_TCP_CONNECTIONS}"),
        ));
    }

    let (ingress, input) = mpsc::channel(PACKET_QUEUE_DEPTH);
    let (output, egress) = mpsc::channel(PACKET_QUEUE_DEPTH);
    let (accepted, accepted_rx) = mpsc::channel(max_connections);
    let notify = Arc::new(Notify::new());
    let mut device = TcpVirtualDevice::new(mtu as usize, output);
    let interface = create_interface(&mut device)?;
    let runner = Box::pin(run_tcp_stack(
        device,
        interface,
        input,
        accepted,
        max_connections,
        notify.clone(),
    ));

    Ok((
        runner,
        TcpListener {
            accepted: accepted_rx,
            notify: notify.clone(),
        },
        TcpPacketIo {
            ingress,
            egress,
            notify,
        },
    ))
}
