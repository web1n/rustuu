use async_trait::async_trait;
use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr, SocketAddr, SocketAddrV4};
use std::num::NonZeroU32;
use std::sync::Arc;
use tokio::net::UdpSocket;
use tokio::sync::{mpsc, Mutex};
use tokio::time::Duration;

use crate::error::ProxyError;
use crate::types::{BoxStream, BoxUdpSession, Endpoint, UdpSession};

#[async_trait]
pub trait Backend: Send + Sync {
    async fn open(&self, target: Endpoint) -> Result<BoxStream, ProxyError>;

    /// Resolves a DNS message locally when possible, then delegates routing
    /// decisions to the active backend. `None` forwards it to its original
    /// DNS destination.
    async fn resolve_dns(&self, query: &[u8]) -> Result<Option<Vec<u8>>, ProxyError> {
        if let Some(response) = uu_net::host_dns_response(query) {
            return Ok(Some(response));
        }
        self.resolve_dns_query(query).await
    }

    /// Resolves a DNS wire query through a trusted resolver when the query
    /// matches the active routing policy. `None` forwards it to its original
    /// DNS destination.
    async fn resolve_dns_query(&self, _query: &[u8]) -> Result<Option<Vec<u8>>, ProxyError> {
        Ok(None)
    }

    async fn open_udp(&self) -> Result<BoxUdpSession, ProxyError> {
        Err(ProxyError::Unsupported(
            "UDP backend is not implemented".to_string(),
        ))
    }

    async fn open_with_sni(
        &self,
        target: Endpoint,
        _sni: Option<&str>,
    ) -> Result<BoxStream, ProxyError> {
        self.open(target).await
    }

    fn supports_udp(&self) -> bool {
        false
    }
}

pub struct DirectBackend;

#[async_trait]
impl Backend for DirectBackend {
    async fn open(&self, target: Endpoint) -> Result<BoxStream, ProxyError> {
        let stream = uu_net::connect_tcp(&target.host, target.port, Duration::from_secs(3)).await?;
        Ok(Box::new(stream))
    }

    fn supports_udp(&self) -> bool {
        true
    }

    async fn open_udp(&self) -> Result<BoxUdpSession, ProxyError> {
        Ok(Box::new(DirectUdpSession::new()))
    }
}

struct DirectUdpSession {
    sockets: Mutex<HashMap<Option<NonZeroU32>, Arc<UdpSocket>>>,
    receive_tx: mpsc::Sender<(Vec<u8>, SocketAddr)>,
    receive_rx: Mutex<mpsc::Receiver<(Vec<u8>, SocketAddr)>>,
    receive_tasks: Mutex<Vec<tokio::task::JoinHandle<()>>>,
}

impl DirectUdpSession {
    fn new() -> Self {
        let (receive_tx, receive_rx) = mpsc::channel(128);
        Self {
            sockets: Mutex::new(HashMap::new()),
            receive_tx,
            receive_rx: Mutex::new(receive_rx),
            receive_tasks: Mutex::new(Vec::new()),
        }
    }

    async fn socket_for(&self, destination: Ipv4Addr) -> Result<Arc<UdpSocket>, ProxyError> {
        let interface = uu_net::egress_interface_v4(destination).await?;
        let mut sockets = self.sockets.lock().await;
        if let Some(socket) = sockets.get(&interface) {
            return Ok(socket.clone());
        }

        let local = SocketAddrV4::new(Ipv4Addr::UNSPECIFIED, 0);
        let socket =
            uu_net::bind_udp_socket_for(local.into(), SocketAddr::new(IpAddr::V4(destination), 0))
                .await?;
        let socket = Arc::new(socket);
        let receive_socket = socket.clone();
        let receive_tx = self.receive_tx.clone();
        let task = tokio::spawn(async move {
            let mut buffer = vec![0; u16::MAX as usize];
            while let Ok((size, peer)) = receive_socket.recv_from(&mut buffer).await {
                if receive_tx
                    .send((buffer[..size].to_vec(), peer))
                    .await
                    .is_err()
                {
                    break;
                }
            }
        });
        self.receive_tasks.lock().await.push(task);
        sockets.insert(interface, socket.clone());
        Ok(socket)
    }
}

impl Drop for DirectUdpSession {
    fn drop(&mut self) {
        for task in self.receive_tasks.get_mut().drain(..) {
            task.abort();
        }
    }
}

#[async_trait]
impl UdpSession for DirectUdpSession {
    async fn send_to(
        &self,
        payload: &[u8],
        _source_port: u16,
        target: &Endpoint,
    ) -> Result<(), ProxyError> {
        let addresses = match target.host.parse::<IpAddr>() {
            Ok(ip) => vec![SocketAddr::new(ip, target.port)],
            Err(_) => uu_net::resolve_host(&target.host, target.port).await?,
        };
        let mut last_error = None;
        for address in addresses {
            let SocketAddr::V4(address) = address else {
                continue;
            };
            let socket = self.socket_for(*address.ip()).await?;
            match send_datagram(&socket, payload, address.into()).await {
                Ok(()) => return Ok(()),
                Err(ProxyError::Io(error)) => last_error = Some(error),
                Err(error) => return Err(error),
            }
        }
        Err(ProxyError::Io(last_error.unwrap_or_else(|| {
            std::io::Error::new(
                std::io::ErrorKind::AddrNotAvailable,
                "no UDP address resolved",
            )
        })))
    }

    async fn recv_from(&self, payload: &mut [u8]) -> Result<(usize, Endpoint), ProxyError> {
        let (datagram, address) = self.receive_rx.lock().await.recv().await.ok_or_else(|| {
            ProxyError::Io(std::io::Error::new(
                std::io::ErrorKind::BrokenPipe,
                "direct UDP receive tasks stopped",
            ))
        })?;
        let size = datagram.len().min(payload.len());
        payload[..size].copy_from_slice(&datagram[..size]);
        Ok((
            size,
            Endpoint {
                host: address.ip().to_string(),
                port: address.port(),
            },
        ))
    }
}

async fn send_datagram(
    socket: &UdpSocket,
    payload: &[u8],
    address: SocketAddr,
) -> Result<(), ProxyError> {
    let size = socket.send_to(payload, address).await?;
    if size == payload.len() {
        return Ok(());
    }
    Err(ProxyError::Io(std::io::Error::new(
        std::io::ErrorKind::WriteZero,
        format!("UDP datagram was truncated: {size}/{} bytes", payload.len()),
    )))
}

#[cfg(test)]
mod tests {
    use std::net::{IpAddr, Ipv4Addr};
    use std::time::Duration;

    use tokio::net::UdpSocket;
    use tokio::time::timeout;

    use super::DirectBackend;
    use crate::{Backend, Endpoint, UdpSession};

    #[tokio::test]
    async fn direct_udp_session_sends_and_returns_the_remote_peer() {
        let server = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
        let server_addr = server.local_addr().unwrap();
        let echo = tokio::spawn(async move {
            let mut input = [0u8; 64];
            let (size, client) = server.recv_from(&mut input).await.unwrap();
            assert_eq!(&input[..size], b"query");
            server.send_to(b"answer", client).await.unwrap();
        });

        let session = DirectBackend.open_udp().await.unwrap();
        session
            .send_to(
                b"query",
                12345,
                &Endpoint {
                    host: server_addr.ip().to_string(),
                    port: server_addr.port(),
                },
            )
            .await
            .unwrap();

        let mut response = [0u8; 64];
        let (size, source) = timeout(Duration::from_secs(1), session.recv_from(&mut response))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(&response[..size], b"answer");
        assert_eq!(source.host, IpAddr::V4(Ipv4Addr::LOCALHOST).to_string());
        assert_eq!(source.port, server_addr.port());
        echo.await.unwrap();
    }
}
