use std::io;
use std::net::SocketAddr;
use std::time::Duration;

use crate::resolve_host;
use tokio::net::TcpStream;

pub async fn connect_tcp(
    host: &str,
    port: u16,
    connect_timeout: Duration,
) -> io::Result<TcpStream> {
    let addresses = resolve_host(host, port).await?;
    connect_tcp_addresses(addresses, connect_timeout).await
}

pub async fn connect_tcp_addresses(
    addresses: Vec<SocketAddr>,
    connect_timeout: Duration,
) -> io::Result<TcpStream> {
    tracing::debug!(addresses = ?addresses, "Resolved TCP target addresses");
    if addresses.is_empty() {
        return Err(io::Error::new(
            io::ErrorKind::AddrNotAvailable,
            "host has no usable address",
        ));
    }
    let mut last_error = None;
    for address in addresses {
        tracing::debug!(%address, "Connecting TCP");
        match crate::platform::connect_tcp_address(address, connect_timeout).await {
            Ok(stream) => {
                tracing::debug!(%address, "TCP connected");
                return Ok(stream);
            }
            Err(error) => {
                tracing::warn!(%address, error = %error, "TCP connection failed");
                last_error = Some(error);
            }
        }
    }
    Err(last_error.unwrap_or_else(|| {
        io::Error::new(io::ErrorKind::ConnectionRefused, "all addresses failed")
    }))
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    use super::connect_tcp;

    #[tokio::test]
    async fn literal_ipv4_connects_to_a_local_listener_without_dns() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.unwrap();
            stream.write_all(b"connected").await.unwrap();
        });

        let mut stream = connect_tcp("127.0.0.1", port, Duration::from_secs(1))
            .await
            .unwrap();
        let mut response = [0u8; 9];
        stream.read_exact(&mut response).await.unwrap();
        assert_eq!(&response, b"connected");
        server.await.unwrap();
    }
}
