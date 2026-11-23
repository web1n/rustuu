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
