use std::io;
use std::net::{Ipv4Addr, SocketAddr};
use std::num::NonZeroU32;
use std::time::Duration;

use tokio::net::{TcpStream, UdpSocket};
use tokio::time::timeout;

pub(crate) async fn current_egress_v4(_destination: Ipv4Addr) -> io::Result<Option<NonZeroU32>> {
    Ok(None)
}

pub(crate) fn interface_name(index: NonZeroU32) -> io::Result<String> {
    Ok(format!("index {}", index.get()))
}

/// Binds a UDP socket using the operating system's normal route selection.
pub async fn bind_udp_socket_for(local: SocketAddr, _remote: SocketAddr) -> io::Result<UdpSocket> {
    UdpSocket::bind(local).await
}

pub(crate) async fn connect_tcp_address(
    address: SocketAddr,
    connect_timeout: Duration,
) -> io::Result<TcpStream> {
    match timeout(connect_timeout, TcpStream::connect(address)).await {
        Ok(result) => result,
        Err(_) => Err(io::Error::new(
            io::ErrorKind::TimedOut,
            "TCP connect timed out",
        )),
    }
}

/// Builds a reqwest client using the operating system's normal route selection.
pub async fn reqwest_client_for_url(
    builder: reqwest::ClientBuilder,
    _url: &str,
) -> io::Result<reqwest::Client> {
    builder.build().map_err(io::Error::other)
}
