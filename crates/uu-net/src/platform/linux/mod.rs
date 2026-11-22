mod routes;
pub(crate) use routes::current_egress_v4;

use std::ffi::CStr;
use std::io;
use std::net::{SocketAddr, SocketAddrV4, UdpSocket as StdUdpSocket};
use std::num::NonZeroU32;
use std::time::Duration;

use socket2::{Domain, Protocol, SockRef, Socket, Type};
use tokio::net::{TcpSocket, TcpStream, UdpSocket};
use tokio::time::timeout;

use crate::interface::{egress_interface_v4, record_egress_interface};

pub(crate) fn interface_name(index: NonZeroU32) -> io::Result<String> {
    let mut name = [0 as libc::c_char; 256];
    let result = unsafe { libc::if_indextoname(index.get(), name.as_mut_ptr()) };
    if result.is_null() {
        return Err(io::Error::last_os_error());
    }
    Ok(unsafe { CStr::from_ptr(name.as_ptr()) }
        .to_string_lossy()
        .into_owned())
}

/// Opens an IPv4 TCP connection bound to the selected network interface.
pub(crate) async fn connect_tcp_v4_on_interface(
    address: SocketAddrV4,
    interface_index: NonZeroU32,
    connect_timeout: Duration,
) -> io::Result<TcpStream> {
    let socket = TcpSocket::new_v4()?;
    SockRef::from(&socket).bind_device_by_index_v4(Some(interface_index))?;
    record_egress_interface(interface_index);
    match timeout(connect_timeout, socket.connect(address.into())).await {
        Ok(result) => result,
        Err(_) => Err(io::Error::new(
            io::ErrorKind::TimedOut,
            "TCP connect timed out",
        )),
    }
}

/// Binds an IPv4 UDP socket to the selected network interface.
pub(crate) fn bind_udp_v4_for_egress(
    local: SocketAddrV4,
    interface_index: NonZeroU32,
) -> io::Result<UdpSocket> {
    let socket = Socket::new(Domain::IPV4, Type::DGRAM, Some(Protocol::UDP))?;
    socket.bind_device_by_index_v4(Some(interface_index))?;
    socket.set_nonblocking(true)?;
    socket.bind(&local.into())?;
    let socket: StdUdpSocket = socket.into();
    UdpSocket::from_std(socket)
}

/// Binds a UDP socket to the physical interface selected for `remote`.
pub async fn bind_udp_socket_for(local: SocketAddr, remote: SocketAddr) -> io::Result<UdpSocket> {
    if let (SocketAddr::V4(local), SocketAddr::V4(remote)) = (local, remote) {
        if let Some(interface_index) = egress_interface_v4(*remote.ip()).await? {
            return bind_udp_v4_for_egress(local, interface_index);
        }
        return UdpSocket::bind(SocketAddr::V4(local)).await;
    }

    UdpSocket::bind(local).await
}

pub(crate) async fn connect_tcp_address(
    address: SocketAddr,
    connect_timeout: Duration,
) -> io::Result<TcpStream> {
    if let SocketAddr::V4(address_v4) = address {
        if let Some(interface_index) = egress_interface_v4(*address_v4.ip()).await? {
            return connect_tcp_v4_on_interface(address_v4, interface_index, connect_timeout)
                .await
                .map_err(|error| {
                    let interface = interface_name(interface_index)
                        .unwrap_or_else(|_| format!("index {}", interface_index));
                    io::Error::new(error.kind(), format!("{error} via interface {interface}"))
                });
        }
    }

    match timeout(connect_timeout, TcpStream::connect(address)).await {
        Ok(result) => result,
        Err(_) => Err(io::Error::new(
            io::ErrorKind::TimedOut,
            "TCP connect timed out",
        )),
    }
}

/// Builds a reqwest client using the physical interface selected for the URL.
pub async fn reqwest_client_for_url(
    mut builder: reqwest::ClientBuilder,
    url: &str,
) -> io::Result<reqwest::Client> {
    let url = reqwest::Url::parse(url)
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidInput, error))?;
    let host = url
        .host_str()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "URL has no host"))?;
    let port = url
        .port_or_known_default()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "URL has no port"))?;
    let address = crate::resolve_host(host, port)
        .await?
        .into_iter()
        .find_map(|address| match address {
            SocketAddr::V4(address) => Some(address),
            SocketAddr::V6(_) => None,
        })
        .ok_or_else(|| io::Error::new(io::ErrorKind::AddrNotAvailable, "no IPv4 address"))?;
    if let Some(interface) = egress_interface_v4(*address.ip()).await? {
        let interface_name = interface_name(interface)?;
        builder = builder
            .resolve(host, SocketAddr::V4(SocketAddrV4::new(*address.ip(), 0)))
            .interface(&interface_name);
    }

    builder.build().map_err(io::Error::other)
}

#[cfg(test)]
mod tests;
