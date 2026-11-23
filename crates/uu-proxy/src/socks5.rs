use std::net::SocketAddr;
use std::sync::Arc;

use fast_socks5::{
    new_udp_header, parse_udp_request,
    server::{run_udp_proxy_custom, Socks5ServerProtocol, SocksServerError},
    ReplyError, Socks5Command,
};
use tokio::net::{TcpStream, UdpSocket};

use crate::backend::Backend;
use crate::bridge::bridge;
use crate::error::ProxyError;
use crate::sniff::inspect_client_stream;
use crate::types::{BoxUdpSession, Endpoint};

pub(crate) async fn handle(client: TcpStream, backend: Arc<dyn Backend>) -> Result<(), ProxyError> {
    let reply_ip = client.local_addr()?.ip();
    let protocol = Socks5ServerProtocol::accept_no_auth(client)
        .await
        .map_err(protocol_error)?;
    let (protocol, command, address) = protocol.read_command().await.map_err(protocol_error)?;
    match command {
        Socks5Command::TCPConnect => {
            let target = endpoint(address);
            let client = protocol
                .reply_success(SocketAddr::from(([0, 0, 0, 0], 0)))
                .await
                .map_err(protocol_error)?;
            let (client, sni) = inspect_client_stream(client).await?;
            let upstream = backend.open_with_sni(target, sni.as_deref()).await?;
            bridge(client, upstream).await
        }
        Socks5Command::UDPAssociate if backend.supports_udp() => {
            let session = backend.open_udp().await?;
            run_udp_proxy_custom(
                protocol,
                &address,
                None,
                reply_ip,
                move |inbound| async move {
                    let inbound = UdpSocket::from_std(inbound.into())
                        .map_err(|error| udp_server_error(error, "wrapping inbound UDP socket"))?;
                    transfer_udp(inbound, session).await
                },
            )
            .await
            .map(|_| ())
            .map_err(protocol_error)
        }
        Socks5Command::UDPAssociate => {
            protocol
                .reply_error(&ReplyError::CommandNotSupported)
                .await
                .map_err(protocol_error)?;
            Err(ProxyError::Unsupported(
                "SOCKS5 UDP ASSOCIATE requires a UDP-capable backend".to_string(),
            ))
        }
        Socks5Command::TCPBind => {
            protocol
                .reply_error(&ReplyError::CommandNotSupported)
                .await
                .map_err(protocol_error)?;
            Err(ProxyError::Unsupported(
                "SOCKS5 TCP BIND is not supported".to_string(),
            ))
        }
    }
}

fn endpoint(address: fast_socks5::util::target_addr::TargetAddr) -> Endpoint {
    let (host, port) = address.into_string_and_port();
    Endpoint { host, port }
}

fn protocol_error(error: impl std::error::Error + Send + Sync + 'static) -> ProxyError {
    ProxyError::Protocol(Box::new(error))
}

async fn transfer_udp(inbound: UdpSocket, session: BoxUdpSession) -> Result<(), SocksServerError> {
    let mut inbound_buf = vec![0u8; 65_535];
    let mut outbound_buf = vec![0u8; 65_535];
    let mut client_addr = None;

    loop {
        tokio::select! {
            received = inbound.recv_from(&mut inbound_buf) => {
                let (size, source) = received
                    .map_err(|error| udp_server_error(error, "receiving SOCKS5 UDP request"))?;
                if let Some(client) = client_addr {
                    if client != source {
                        tracing::debug!(source = %source, expected = %client, "Discarding UDP datagram from a different SOCKS5 client");
                        continue;
                    }
                } else {
                    client_addr = Some(source);
                }

                let (frag, target, data) = parse_udp_request(&inbound_buf[..size]).await?;
                if frag != 0 {
                    tracing::debug!(frag, "Discarding fragmented SOCKS5 UDP datagram");
                    continue;
                }
                let (host, port) = target.into_string_and_port();
                let target = Endpoint { host, port };
                if let Err(error) = session.send_to(data, source.port(), &target).await {
                    tracing::debug!(target = %target.host, port = target.port, error = %error, "UDP backend send failed");
                }
            }
            received = session.recv_from(&mut outbound_buf) => {
                let (size, source) = received
                    .map_err(|error| udp_server_error(error, "receiving UDP backend response"))?;
                let Some(client) = client_addr else {
                    continue;
                };
                let ip = source.host.parse().map_err(|_| udp_server_error(
                    std::io::Error::new(std::io::ErrorKind::InvalidData, "UDP response source is not an IP address"),
                    "encoding SOCKS5 UDP response",
                ))?;
                let mut response = new_udp_header(std::net::SocketAddr::new(ip, source.port))?;
                response.extend_from_slice(&outbound_buf[..size]);
                inbound
                    .send_to(&response, client)
                    .await
                    .map_err(|error| udp_server_error(error, "sending SOCKS5 UDP response"))?;
            }
        }
    }
}

fn udp_server_error(error: impl std::fmt::Display, context: &'static str) -> SocksServerError {
    SocksServerError::Io {
        source: std::io::Error::other(error.to_string()),
        context,
    }
}

#[cfg(test)]
mod tests {
    use std::net::{Ipv4Addr, SocketAddr};
    use std::sync::Arc;
    use std::time::Duration;

    use fast_socks5::new_udp_header;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::{TcpListener, TcpStream, UdpSocket};
    use tokio::sync::{mpsc, Mutex};
    use tokio::time::timeout;

    use super::transfer_udp;
    use crate::{Backend, BoxStream, Endpoint, ProxyError, UdpSession};

    struct SentDatagram {
        payload: Vec<u8>,
        source_port: u16,
        target: Endpoint,
    }

    struct MockSession {
        sent: mpsc::UnboundedSender<SentDatagram>,
        responses: Mutex<mpsc::UnboundedReceiver<(Vec<u8>, Endpoint)>>,
    }

    struct OpenedTunnel {
        target: Endpoint,
        sni: Option<String>,
    }

    struct TunnelBackend {
        opened: mpsc::UnboundedSender<OpenedTunnel>,
    }

    #[async_trait::async_trait]
    impl Backend for TunnelBackend {
        async fn open(&self, target: Endpoint) -> Result<BoxStream, ProxyError> {
            self.open_with_sni(target, None).await
        }

        async fn open_with_sni(
            &self,
            target: Endpoint,
            sni: Option<&str>,
        ) -> Result<BoxStream, ProxyError> {
            self.opened
                .send(OpenedTunnel {
                    target,
                    sni: sni.map(str::to_string),
                })
                .map_err(|_| ProxyError::Unsupported("test receiver closed".into()))?;
            let (client, mut upstream) = tokio::io::duplex(1024);
            tokio::spawn(async move {
                let mut request = Vec::new();
                upstream.read_to_end(&mut request).await.unwrap();
                upstream.write_all(&request).await.unwrap();
                upstream.shutdown().await.unwrap();
            });
            Ok(Box::new(client))
        }
    }

    #[async_trait::async_trait]
    impl UdpSession for MockSession {
        async fn send_to(
            &self,
            payload: &[u8],
            source_port: u16,
            target: &Endpoint,
        ) -> Result<(), ProxyError> {
            self.sent
                .send(SentDatagram {
                    payload: payload.to_vec(),
                    source_port,
                    target: target.clone(),
                })
                .map_err(|_| ProxyError::Unsupported("test receiver closed".into()))
        }

        async fn recv_from(&self, payload: &mut [u8]) -> Result<(usize, Endpoint), ProxyError> {
            let (response, source) = self
                .responses
                .lock()
                .await
                .recv()
                .await
                .ok_or_else(|| ProxyError::Unsupported("test response closed".into()))?;
            payload[..response.len()].copy_from_slice(&response);
            Ok((response.len(), source))
        }
    }

    #[tokio::test]
    async fn udp_association_forwards_datagrams_and_encodes_the_response_source() {
        let inbound = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
        let server_addr = inbound.local_addr().unwrap();
        let client = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
        let client_addr = client.local_addr().unwrap();
        let (sent_tx, mut sent_rx) = mpsc::unbounded_channel();
        let (response_tx, response_rx) = mpsc::unbounded_channel();
        let session = Box::new(MockSession {
            sent: sent_tx,
            responses: Mutex::new(response_rx),
        });
        let task = tokio::spawn(transfer_udp(inbound, session));

        let target = SocketAddr::from(([198, 51, 100, 7], 5353));
        let mut request = new_udp_header(target).unwrap();
        request.extend_from_slice(b"query");
        client.send_to(&request, server_addr).await.unwrap();

        let sent = timeout(Duration::from_secs(1), sent_rx.recv())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(sent.payload, b"query");
        assert_eq!(sent.source_port, client_addr.port());
        assert_eq!(sent.target.host, "198.51.100.7");
        assert_eq!(sent.target.port, 5353);

        response_tx
            .send((
                b"answer".to_vec(),
                Endpoint {
                    host: "203.0.113.9".to_string(),
                    port: 1234,
                },
            ))
            .unwrap();
        let mut wire = [0u8; 128];
        let (size, actual_source) = timeout(Duration::from_secs(1), client.recv_from(&mut wire))
            .await
            .unwrap()
            .unwrap();
        let mut expected = new_udp_header(SocketAddr::from(([203, 0, 113, 9], 1234))).unwrap();
        expected.extend_from_slice(b"answer");
        assert_eq!(&wire[..size], expected);
        assert_eq!(actual_source, server_addr);

        task.abort();
        let _ = task.await;
    }

    #[tokio::test]
    async fn tcp_connect_handshake_opens_the_domain_target_and_bridges_stream_bytes() {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
        let proxy_addr = listener.local_addr().unwrap();
        let (opened_tx, mut opened_rx) = mpsc::unbounded_channel();
        let backend = Arc::new(TunnelBackend { opened: opened_tx });
        let server = tokio::spawn(async move {
            let (client, _) = listener.accept().await.unwrap();
            super::handle(client, backend).await.unwrap();
        });

        let mut client = TcpStream::connect(proxy_addr).await.unwrap();
        client.write_all(&[0x05, 0x01, 0x00]).await.unwrap();
        let mut greeting = [0u8; 2];
        timeout(Duration::from_secs(1), client.read_exact(&mut greeting))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(greeting, [0x05, 0x00]);

        let host = b"tunnel.example";
        let mut command = vec![0x05, 0x01, 0x00, 0x03, host.len() as u8];
        command.extend_from_slice(host);
        command.extend_from_slice(&443u16.to_be_bytes());
        client.write_all(&command).await.unwrap();
        let mut reply = [0u8; 10];
        timeout(Duration::from_secs(1), client.read_exact(&mut reply))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(&reply[..2], &[0x05, 0x00]);

        client.write_all(b"tcp-tunnel-data").await.unwrap();
        client.shutdown().await.unwrap();
        let mut response = Vec::new();
        timeout(Duration::from_secs(2), client.read_to_end(&mut response))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(response, b"tcp-tunnel-data");

        let opened = timeout(Duration::from_secs(1), opened_rx.recv())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(opened.target.host, "tunnel.example");
        assert_eq!(opened.target.port, 443);
        assert_eq!(opened.sni, None);
        server.await.unwrap();
    }
}
