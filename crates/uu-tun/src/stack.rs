use std::io;
use std::sync::Arc;

use futures::{Sink, SinkExt, Stream, StreamExt};
use netstack_smoltcp::udp::UdpSocket;
use netstack_smoltcp::{Stack as NetstackStack, StackBuilder};
use smoltcp::wire::{IpProtocol, IpVersion, Ipv4Packet, Ipv6Packet};
use tokio::sync::{mpsc, Notify};

use crate::tcp_stack::{build_tcp_stack, TcpPacketIo, TcpRunner};
use crate::PacketDevice;
use crate::TcpListener;

const MAX_IP_PACKET_SIZE: usize = u16::MAX as usize + 40;
const DEFAULT_TCP_CONNECTIONS: usize = 128;

/// The smoltcp-backed packet stack and the TCP/UDP interfaces it exposes.
pub struct IpStack {
    pub packets: PacketStack,
    pub runner: TcpRunner,
    pub udp: UdpSocket,
    pub tcp: TcpListener,
}

pub struct PacketStack {
    netstack: NetstackStack,
    tcp: TcpPacketIo,
}

/// Builds an IPv4/IPv6 IP packet stack without opening a system TUN device.
pub fn build_ip_stack(mtu: u16) -> io::Result<IpStack> {
    build_ip_stack_with_tcp_limit(mtu, DEFAULT_TCP_CONNECTIONS)
}

/// Builds an IP packet stack with a hard limit on TCP sockets allocated for
/// incoming connections.
pub fn build_ip_stack_with_tcp_limit(mtu: u16, max_tcp_connections: usize) -> io::Result<IpStack> {
    if mtu == 0 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "IP stack MTU must be greater than zero",
        ));
    }

    let (netstack, _runner, udp, _tcp) = StackBuilder::default()
        .enable_tcp(false)
        .enable_udp(true)
        .enable_icmp(false)
        .mtu(usize::from(mtu))
        .build()?;
    let (runner, tcp, tcp_packets) = build_tcp_stack(mtu, max_tcp_connections)?;

    Ok(IpStack {
        packets: PacketStack {
            netstack,
            tcp: tcp_packets,
        },
        runner,
        udp: udp.ok_or_else(|| {
            io::Error::other("UDP was enabled but netstack did not provide a UDP socket")
        })?,
        tcp,
    })
}

/// Moves complete IP packets between a packet device and the IP stack.
///
/// The stack's runner and TCP/UDP handlers are owned by the caller and should
/// be started concurrently with this loop. This loop does not configure routes
/// or require elevated privileges by itself.
pub async fn run_packet_io<D: PacketDevice>(device: D, stack: PacketStack) -> io::Result<()> {
    let PacketStack { netstack, tcp } = stack;
    let (packet_sink, packet_stream) = netstack.split();
    let device = Arc::new(device);
    let input_pump =
        pump_device_to_stack(device.clone(), packet_sink, tcp.ingress, tcp.notify.clone());
    let output_pump = pump_stack_to_device(device, packet_stream, tcp.egress, tcp.notify);

    tokio::select! {
        result = input_pump => result,
        result = output_pump => result,
    }
}

async fn pump_device_to_stack<D, S>(
    device: Arc<D>,
    mut packet_sink: S,
    tcp_ingress: mpsc::Sender<Vec<u8>>,
    tcp_notify: Arc<Notify>,
) -> io::Result<()>
where
    D: PacketDevice,
    S: Sink<Vec<u8>, Error = io::Error> + Unpin,
{
    let mut input_buffer = vec![0u8; MAX_IP_PACKET_SIZE];
    loop {
        let packet_len = device.recv_packet(&mut input_buffer).await?;
        if packet_len == 0 || packet_len > input_buffer.len() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "packet device returned an invalid packet length",
            ));
        }

        let packet = input_buffer[..packet_len].to_vec();
        match is_udp_packet(&packet) {
            Some(false) => {
                tcp_ingress
                    .send(packet)
                    .await
                    .map_err(|error| io::Error::new(io::ErrorKind::BrokenPipe, error))?;
                tcp_notify.notify_one();
            }
            Some(true) | None => packet_sink.send(packet).await?,
        }
    }
}

async fn pump_stack_to_device<D, S>(
    device: Arc<D>,
    mut packet_stream: S,
    mut tcp_egress: mpsc::Receiver<Vec<u8>>,
    tcp_notify: Arc<Notify>,
) -> io::Result<()>
where
    D: PacketDevice,
    S: Stream<Item = io::Result<Vec<u8>>> + Unpin,
{
    let mut netstack_open = true;
    let mut tcp_open = true;
    while netstack_open || tcp_open {
        let packet = tokio::select! {
            packet = packet_stream.next(), if netstack_open => match packet {
                Some(packet) => packet?,
                None => {
                    netstack_open = false;
                    continue;
                }
            },
            packet = tcp_egress.recv(), if tcp_open => match packet {
                Some(packet) => {
                    tcp_notify.notify_one();
                    packet
                }
                None => {
                    tcp_open = false;
                    continue;
                }
            },
        };
        let sent = device.send_packet(&packet).await?;
        if sent != packet.len() {
            return Err(io::Error::new(
                io::ErrorKind::WriteZero,
                "packet device did not accept the full IP packet",
            ));
        }
    }
    Ok(())
}

fn is_udp_packet(packet: &[u8]) -> Option<bool> {
    match IpVersion::of_packet(packet).ok()? {
        IpVersion::Ipv4 => {
            let ip = Ipv4Packet::new_checked(packet).ok()?;
            Some(ip.next_header() == IpProtocol::Udp)
        }
        IpVersion::Ipv6 => {
            let ip = Ipv6Packet::new_checked(packet).ok()?;
            Some(ip.next_header() == IpProtocol::Udp)
        }
    }
}

#[cfg(test)]
#[path = "stack/tests.rs"]
mod tests;
