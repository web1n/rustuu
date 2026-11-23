use std::io;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::time::Duration;

use etherparse::{NetSlice, PacketBuilder, SlicedPacket, TransportSlice};
use futures::{SinkExt, StreamExt};

use crate::{IpStack, MemoryPacketDevice, PacketDevice};

use super::{build_ip_stack, run_packet_io};

#[test]
fn builds_tcp_udp_stack_without_opening_a_system_tun() {
    let stack = build_ip_stack(1500).unwrap();
    drop(stack);
}

#[test]
fn rejects_zero_stack_mtu() {
    let error = build_ip_stack(0).err().unwrap();
    assert_eq!(error.kind(), io::ErrorKind::InvalidInput);
}

#[tokio::test]
async fn packet_loop_validates_packets_using_only_memory_devices() {
    let (device, peer) = MemoryPacketDevice::pair(1).unwrap();
    let stack = build_ip_stack(1500).unwrap();
    let packet_loop = tokio::spawn(run_packet_io(device, stack.packets));

    peer.send_packet(b"not an IP packet").await.unwrap();

    let error = packet_loop.await.unwrap().unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::InvalidInput);
}

#[tokio::test]
async fn packet_loop_returns_when_packet_peer_closes() {
    let (device, peer) = MemoryPacketDevice::pair(1).unwrap();
    let IpStack {
        packets,
        runner,
        udp,
        tcp,
    } = build_ip_stack(1500).unwrap();
    let runner_task = tokio::spawn(runner);
    let packet_loop = tokio::spawn(run_packet_io(device, packets));

    drop(peer);

    let error = tokio::time::timeout(Duration::from_secs(2), packet_loop)
        .await
        .expect("packet loop should stop when its peer closes")
        .unwrap()
        .unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::BrokenPipe);

    runner_task.abort();
    drop((udp, tcp));
}

#[tokio::test]
async fn memory_packet_loop_runs_a_udp_echo_without_system_tun() {
    let (device, peer) = MemoryPacketDevice::pair(4).unwrap();
    let IpStack {
        packets,
        runner,
        udp,
        tcp: _,
    } = build_ip_stack(1500).unwrap();
    let runner_task = tokio::spawn(runner);
    let packet_loop = tokio::spawn(run_packet_io(device, packets));

    let echo_task = tokio::spawn(async move {
        let (mut udp_reader, mut udp_writer) = udp.split();
        let (payload, source, destination) = udp_reader
            .next()
            .await
            .ok_or_else(|| io::Error::new(io::ErrorKind::UnexpectedEof, "UDP stream closed"))?;
        udp_writer
            .send((payload, destination, source))
            .await
            .map_err(io::Error::other)
    });

    let client = SocketAddr::from((Ipv4Addr::new(192, 0, 2, 2), 41000));
    let server = SocketAddr::from((Ipv4Addr::new(198, 51, 100, 53), 53));
    let mut request = Vec::new();
    PacketBuilder::ipv4(
        match client.ip() {
            IpAddr::V4(address) => address.octets(),
            IpAddr::V6(_) => unreachable!(),
        },
        match server.ip() {
            IpAddr::V4(address) => address.octets(),
            IpAddr::V6(_) => unreachable!(),
        },
        20,
    )
    .udp(client.port(), server.port())
    .write(&mut request, b"ping")
    .unwrap();
    peer.send_packet(&request).await.unwrap();

    let mut response = [0u8; 1500];
    let response_len =
        tokio::time::timeout(Duration::from_secs(2), peer.recv_packet(&mut response))
            .await
            .expect("UDP echo should return a packet")
            .unwrap();
    let parsed = SlicedPacket::from_ip(&response[..response_len]).unwrap();
    let ip = parsed.net.unwrap();
    let (source_ip, destination_ip) = match ip {
        NetSlice::Ipv4(ip) => (
            IpAddr::V4(ip.header().source_addr()),
            IpAddr::V4(ip.header().destination_addr()),
        ),
        NetSlice::Ipv6(ip) => (
            IpAddr::V6(ip.header().source_addr()),
            IpAddr::V6(ip.header().destination_addr()),
        ),
    };
    assert_eq!(source_ip, server.ip());
    assert_eq!(destination_ip, client.ip());
    match parsed.transport.unwrap() {
        TransportSlice::Udp(udp) => {
            assert_eq!(udp.source_port(), server.port());
            assert_eq!(udp.destination_port(), client.port());
            assert_eq!(udp.payload(), b"ping");
        }
        other => panic!("expected UDP response, got {other:?}"),
    }

    echo_task.await.unwrap().unwrap();
    packet_loop.abort();
    runner_task.abort();
}

#[tokio::test]
async fn memory_packet_loop_runs_an_ipv6_udp_echo_without_system_tun() {
    let (device, peer) = MemoryPacketDevice::pair(4).unwrap();
    let IpStack {
        packets,
        runner,
        udp,
        tcp: _,
    } = build_ip_stack(1500).unwrap();
    let runner_task = tokio::spawn(runner);
    let packet_task = tokio::spawn(run_packet_io(device, packets));

    let echo_task = tokio::spawn(async move {
        let (mut udp_reader, mut udp_writer) = udp.split();
        let (payload, source, destination) = udp_reader
            .next()
            .await
            .ok_or_else(|| io::Error::new(io::ErrorKind::UnexpectedEof, "UDP stream closed"))?;
        udp_writer
            .send((payload, destination, source))
            .await
            .map_err(io::Error::other)
    });

    let client = SocketAddr::from(("2001:db8::2".parse::<std::net::Ipv6Addr>().unwrap(), 41000));
    let server = SocketAddr::from(("2001:db8::53".parse::<std::net::Ipv6Addr>().unwrap(), 53));
    let mut request = Vec::new();
    PacketBuilder::ipv6(
        match client.ip() {
            IpAddr::V6(address) => address.octets(),
            IpAddr::V4(_) => unreachable!(),
        },
        match server.ip() {
            IpAddr::V6(address) => address.octets(),
            IpAddr::V4(_) => unreachable!(),
        },
        64,
    )
    .udp(client.port(), server.port())
    .write(&mut request, b"ping-v6")
    .unwrap();
    peer.send_packet(&request).await.unwrap();

    let mut response = [0u8; 1500];
    let response_len =
        tokio::time::timeout(Duration::from_secs(2), peer.recv_packet(&mut response))
            .await
            .expect("IPv6 UDP echo should return a packet")
            .unwrap();
    let parsed = SlicedPacket::from_ip(&response[..response_len]).unwrap();
    let (source_ip, destination_ip) = match parsed.net.unwrap() {
        NetSlice::Ipv6(ip) => (
            IpAddr::V6(ip.header().source_addr()),
            IpAddr::V6(ip.header().destination_addr()),
        ),
        NetSlice::Ipv4(_) => panic!("expected IPv6 response"),
    };
    assert_eq!(source_ip, server.ip());
    assert_eq!(destination_ip, client.ip());
    match parsed.transport.unwrap() {
        TransportSlice::Udp(udp) => {
            assert_eq!(udp.source_port(), server.port());
            assert_eq!(udp.destination_port(), client.port());
            assert_eq!(udp.payload(), b"ping-v6");
        }
        other => panic!("expected UDP response, got {other:?}"),
    }

    echo_task.await.unwrap().unwrap();
    packet_task.abort();
    runner_task.abort();
}
