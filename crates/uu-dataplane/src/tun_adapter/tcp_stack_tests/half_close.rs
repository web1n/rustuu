use std::net::{Ipv4Addr, SocketAddr};
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::sync::mpsc;
use tokio::time::timeout;
use tokio_util::sync::CancellationToken;
use uu_proxy::{Backend, BoxStream, BoxUdpSession, Endpoint, ProxyError};
use uu_tun::{MemoryPacketDevice, PacketDevice};

use crate::tun_adapter::tcp_test_support::{
    recv_tcp_segment, tcp_fin_packet, tcp_packet, TcpPacketSpec,
};
use crate::tun_adapter::{run_tun_data_plane, TunDataPlaneConfig};

struct ReplyAfterEofBackend {
    received: mpsc::Sender<Vec<u8>>,
}

#[async_trait]
impl Backend for ReplyAfterEofBackend {
    async fn open(&self, target: Endpoint) -> Result<BoxStream, ProxyError> {
        self.open_with_sni(target, None).await
    }

    async fn open_with_sni(
        &self,
        _target: Endpoint,
        _sni: Option<&str>,
    ) -> Result<BoxStream, ProxyError> {
        let (client, mut server) = tokio::io::duplex(1024);
        let received = self.received.clone();
        tokio::spawn(async move {
            let mut request = Vec::new();
            if server.read_to_end(&mut request).await.is_ok() {
                let _ = received.send(request).await;
                let _ = server.write_all(b"reply after FIN").await;
                let _ = server.shutdown().await;
            }
        });
        Ok(Box::new(client))
    }

    async fn open_udp(&self) -> Result<BoxUdpSession, ProxyError> {
        Err(ProxyError::Unsupported("UDP unused in TCP test".to_owned()))
    }
}

#[tokio::test]
async fn tcp_half_close_forwards_the_final_backend_response() {
    let (device, peer) = MemoryPacketDevice::pair(16).unwrap();
    let (received_tx, mut received_rx) = mpsc::channel(1);
    let cancellation = CancellationToken::new();
    let task = tokio::spawn(run_tun_data_plane(
        device,
        Arc::new(ReplyAfterEofBackend {
            received: received_tx,
        }),
        TunDataPlaneConfig::default(),
        cancellation.clone(),
    ));

    let client = SocketAddr::from((Ipv4Addr::new(192, 0, 2, 42), 41042));
    let server = SocketAddr::from((Ipv4Addr::new(198, 51, 100, 42), 443));
    let client_isn = 3000;
    peer.send_packet(&tcp_packet(
        client,
        server,
        TcpPacketSpec {
            sequence: client_isn,
            acknowledgment: 0,
            syn: true,
            ack: false,
            psh: false,
            payload: b"",
        },
    ))
    .await
    .unwrap();
    let syn_ack = timeout(Duration::from_secs(2), recv_tcp_segment(&peer))
        .await
        .unwrap()
        .unwrap();
    let client_sequence = client_isn + 1;
    let server_sequence = syn_ack.sequence + 1;

    peer.send_packet(&tcp_packet(
        client,
        server,
        TcpPacketSpec {
            sequence: client_sequence,
            acknowledgment: server_sequence,
            syn: false,
            ack: true,
            psh: false,
            payload: b"request",
        },
    ))
    .await
    .unwrap();
    peer.send_packet(&tcp_fin_packet(
        client,
        server,
        client_sequence + b"request".len() as u32,
        server_sequence,
    ))
    .await
    .unwrap();

    let request = timeout(Duration::from_secs(2), received_rx.recv())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(request, b"request");

    let expected_response = b"reply after FIN";
    let client_sequence_after_fin = client_sequence + b"request".len() as u32 + 1;
    let mut server_acknowledgment = server_sequence;
    let mut response = Vec::new();
    let mut saw_server_fin = false;
    timeout(Duration::from_secs(3), async {
        while response.len() < expected_response.len() || !saw_server_fin {
            let segment = recv_tcp_segment(&peer).await.unwrap();
            if segment.source == server.ip()
                && segment.destination == client.ip()
                && segment.source_port == server.port()
                && segment.destination_port == client.port()
            {
                response.extend_from_slice(&segment.payload);
                server_acknowledgment =
                    segment.sequence + segment.payload.len() as u32 + u32::from(segment.fin);
                saw_server_fin |= segment.fin;
                peer.send_packet(&tcp_packet(
                    client,
                    server,
                    TcpPacketSpec {
                        sequence: client_sequence_after_fin,
                        acknowledgment: server_acknowledgment,
                        syn: false,
                        ack: true,
                        psh: false,
                        payload: b"",
                    },
                ))
                .await
                .unwrap();
            }
        }
    })
    .await
    .expect("backend reply and FIN should reach the half-closed client");
    assert_eq!(response, expected_response);
    assert!(saw_server_fin);

    cancellation.cancel();
    timeout(Duration::from_secs(2), task)
        .await
        .unwrap()
        .unwrap()
        .unwrap();
}
