use std::net::{Ipv4Addr, SocketAddrV4};
use std::num::NonZeroU32;
use std::time::Duration;

use socket2::SockRef;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, UdpSocket};
use tokio::time::timeout;

use super::{bind_udp_v4_for_egress, connect_tcp_v4_on_interface, reqwest_client_for_url};
use crate::interface::BOUND_EGRESS_INTERFACES;

#[tokio::test]
async fn tcp_connection_is_bound_to_the_requested_interface() {
    let interface_index = loopback_interface_index();
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
    let address = match listener.local_addr().unwrap() {
        std::net::SocketAddr::V4(address) => address,
        std::net::SocketAddr::V6(_) => unreachable!(),
    };
    let server = tokio::spawn(async move {
        let (mut stream, _) = listener.accept().await.unwrap();
        let mut request = [0; 4];
        stream.read_exact(&mut request).await.unwrap();
        stream.write_all(&request).await.unwrap();
    });

    let mut stream = connect_tcp_v4_on_interface(address, interface_index, Duration::from_secs(2))
        .await
        .unwrap();
    stream.write_all(b"test").await.unwrap();
    let mut response = [0; 4];
    timeout(Duration::from_secs(2), stream.read_exact(&mut response))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(&response, b"test");
    assert!(BOUND_EGRESS_INTERFACES
        .get()
        .unwrap()
        .lock()
        .unwrap()
        .contains(&interface_index));
    server.await.unwrap();
}

#[tokio::test]
async fn udp_socket_is_bound_to_the_requested_interface() {
    let interface_index = loopback_interface_index();
    let receiver = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
    let target = match receiver.local_addr().unwrap() {
        std::net::SocketAddr::V4(address) => address,
        std::net::SocketAddr::V6(_) => unreachable!(),
    };
    let socket =
        bind_udp_v4_for_egress(SocketAddrV4::new(Ipv4Addr::UNSPECIFIED, 0), interface_index)
            .unwrap();
    assert_eq!(
        SockRef::from(&socket).device_index_v4().unwrap(),
        Some(interface_index)
    );

    socket.send_to(b"test", target).await.unwrap();
    let mut buffer = [0; 4];
    let (size, _) = timeout(Duration::from_secs(2), receiver.recv_from(&mut buffer))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(&buffer[..size], b"test");
}

#[tokio::test]
async fn reqwest_uses_the_resolved_physical_interface() {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
    let address = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        let (mut stream, _) = listener.accept().await.unwrap();
        let mut request = [0; 4];
        stream.read_exact(&mut request).await.unwrap();
        assert_eq!(&request, b"GET ");
        stream
            .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok")
            .await
            .unwrap();
    });

    let client = reqwest_client_for_url(reqwest::Client::builder(), &format!("http://{address}/"))
        .await
        .unwrap();
    let response = client
        .get(format!("http://{address}/"))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), reqwest::StatusCode::OK);
    assert_eq!(response.bytes().await.unwrap(), "ok");
    server.await.unwrap();
}

fn loopback_interface_index() -> NonZeroU32 {
    let index = unsafe { libc::if_nametoindex(c"lo".as_ptr()) };
    NonZeroU32::new(index).expect("loopback interface exists")
}
