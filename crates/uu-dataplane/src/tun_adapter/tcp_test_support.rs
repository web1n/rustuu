use std::net::{IpAddr, SocketAddr};

use async_trait::async_trait;
use etherparse::{NetSlice, PacketBuilder, SlicedPacket, TcpHeader, TransportSlice};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::sync::mpsc;
use uu_proxy::{Backend, BoxStream, BoxUdpSession, Endpoint, ProxyError};
use uu_tun::{MemoryPacketDevice, PacketDevice};

pub(super) struct EchoBackend {
    pub(super) opened: mpsc::Sender<(Endpoint, Option<String>)>,
}

#[async_trait]
impl Backend for EchoBackend {
    async fn open(&self, target: Endpoint) -> Result<BoxStream, ProxyError> {
        self.open_with_sni(target, None).await
    }

    async fn open_with_sni(
        &self,
        target: Endpoint,
        sni: Option<&str>,
    ) -> Result<BoxStream, ProxyError> {
        self.opened
            .send((target, sni.map(str::to_owned)))
            .await
            .map_err(|error| ProxyError::Unsupported(error.to_string()))?;

        let (client, mut server) = tokio::io::duplex(1024);
        tokio::spawn(async move {
            let mut buffer = [0u8; 1024];
            loop {
                let size = match server.read(&mut buffer).await {
                    Ok(0) | Err(_) => break,
                    Ok(size) => size,
                };
                if server.write_all(&buffer[..size]).await.is_err() {
                    break;
                }
            }
        });
        Ok(Box::new(client))
    }

    async fn open_udp(&self) -> Result<BoxUdpSession, ProxyError> {
        Err(ProxyError::Unsupported("UDP unused in TCP test".to_owned()))
    }
}

#[derive(Debug)]
pub(super) struct TcpSegment {
    pub(super) source: IpAddr,
    pub(super) destination: IpAddr,
    pub(super) source_port: u16,
    pub(super) destination_port: u16,
    pub(super) sequence: u32,
    pub(super) acknowledgment: u32,
    pub(super) syn: bool,
    pub(super) ack: bool,
    pub(super) fin: bool,
    pub(super) payload: Vec<u8>,
}

pub(super) struct TcpPacketSpec<'a> {
    pub(super) sequence: u32,
    pub(super) acknowledgment: u32,
    pub(super) syn: bool,
    pub(super) ack: bool,
    pub(super) psh: bool,
    pub(super) payload: &'a [u8],
}

pub(super) fn tcp_packet(
    source: SocketAddr,
    destination: SocketAddr,
    spec: TcpPacketSpec<'_>,
) -> Vec<u8> {
    let mut tcp = TcpHeader::new(source.port(), destination.port(), spec.sequence, u16::MAX);
    tcp.acknowledgment_number = spec.acknowledgment;
    tcp.syn = spec.syn;
    tcp.ack = spec.ack;
    tcp.psh = spec.psh;
    let mut bytes = Vec::new();
    PacketBuilder::ipv4(
        match source.ip() {
            IpAddr::V4(ip) => ip.octets(),
            IpAddr::V6(_) => unreachable!(),
        },
        match destination.ip() {
            IpAddr::V4(ip) => ip.octets(),
            IpAddr::V6(_) => unreachable!(),
        },
        64,
    )
    .tcp_header(tcp)
    .write(&mut bytes, spec.payload)
    .unwrap();
    bytes
}

pub(super) fn tcp_fin_packet(
    source: SocketAddr,
    destination: SocketAddr,
    sequence: u32,
    acknowledgment: u32,
) -> Vec<u8> {
    let mut tcp = TcpHeader::new(source.port(), destination.port(), sequence, u16::MAX);
    tcp.acknowledgment_number = acknowledgment;
    tcp.ack = true;
    tcp.fin = true;
    let mut packet = Vec::new();
    PacketBuilder::ipv4(
        match source.ip() {
            IpAddr::V4(ip) => ip.octets(),
            IpAddr::V6(_) => unreachable!(),
        },
        match destination.ip() {
            IpAddr::V4(ip) => ip.octets(),
            IpAddr::V6(_) => unreachable!(),
        },
        64,
    )
    .tcp_header(tcp)
    .write(&mut packet, &[])
    .unwrap();
    packet
}

pub(super) fn tcp_rst_packet(
    source: SocketAddr,
    destination: SocketAddr,
    sequence: u32,
    acknowledgment: u32,
) -> Vec<u8> {
    let mut tcp = TcpHeader::new(source.port(), destination.port(), sequence, u16::MAX);
    tcp.acknowledgment_number = acknowledgment;
    tcp.ack = true;
    tcp.rst = true;
    let mut packet = Vec::new();
    PacketBuilder::ipv4(
        match source.ip() {
            IpAddr::V4(ip) => ip.octets(),
            IpAddr::V6(_) => unreachable!(),
        },
        match destination.ip() {
            IpAddr::V4(ip) => ip.octets(),
            IpAddr::V6(_) => unreachable!(),
        },
        64,
    )
    .tcp_header(tcp)
    .write(&mut packet, &[])
    .unwrap();
    packet
}

pub(super) async fn recv_tcp_segment(peer: &MemoryPacketDevice) -> std::io::Result<TcpSegment> {
    let mut packet = [0u8; 1500];
    let size = peer.recv_packet(&mut packet).await?;
    let parsed = SlicedPacket::from_ip(&packet[..size])
        .map_err(|error| std::io::Error::new(std::io::ErrorKind::InvalidData, error))?;
    let (source, destination) = match parsed.net.unwrap() {
        NetSlice::Ipv4(ip) => (
            IpAddr::V4(ip.header().source_addr()),
            IpAddr::V4(ip.header().destination_addr()),
        ),
        NetSlice::Ipv6(ip) => (
            IpAddr::V6(ip.header().source_addr()),
            IpAddr::V6(ip.header().destination_addr()),
        ),
    };
    let TransportSlice::Tcp(tcp) = parsed.transport.unwrap() else {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "expected TCP packet",
        ));
    };
    Ok(TcpSegment {
        source,
        destination,
        source_port: tcp.source_port(),
        destination_port: tcp.destination_port(),
        sequence: tcp.sequence_number(),
        acknowledgment: tcp.acknowledgment_number(),
        syn: tcp.syn(),
        ack: tcp.ack(),
        fin: tcp.fin(),
        payload: tcp.payload().to_vec(),
    })
}
