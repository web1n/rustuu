use std::io;

use smoltcp::iface::{Config as InterfaceConfig, Interface};
use smoltcp::phy::{Device, DeviceCapabilities, Medium, RxToken, TxToken};
use smoltcp::time::Instant;
use smoltcp::wire::{HardwareAddress, IpAddress, IpCidr, Ipv4Address, Ipv6Address};
use tokio::sync::mpsc::{Permit, Sender};

pub(super) struct TcpVirtualDevice {
    mtu: usize,
    pub(super) pending_packet: Option<Vec<u8>>,
    output: Sender<Vec<u8>>,
}

impl TcpVirtualDevice {
    pub(super) fn new(mtu: usize, output: Sender<Vec<u8>>) -> Self {
        Self {
            mtu,
            pending_packet: None,
            output,
        }
    }
}

impl Device for TcpVirtualDevice {
    type RxToken<'a>
        = TcpRxToken
    where
        Self: 'a;
    type TxToken<'a>
        = TcpTxToken<'a>
    where
        Self: 'a;

    fn receive(&mut self, _timestamp: Instant) -> Option<(Self::RxToken<'_>, Self::TxToken<'_>)> {
        let permit = self.output.try_reserve().ok()?;
        let packet = self.pending_packet.take()?;
        Some((TcpRxToken(packet), TcpTxToken { permit }))
    }

    fn transmit(&mut self, _timestamp: Instant) -> Option<Self::TxToken<'_>> {
        self.output
            .try_reserve()
            .ok()
            .map(|permit| TcpTxToken { permit })
    }

    fn capabilities(&self) -> DeviceCapabilities {
        let mut capabilities = DeviceCapabilities::default();
        capabilities.medium = Medium::Ip;
        capabilities.max_transmission_unit = self.mtu;
        capabilities.max_burst_size = Some(1);
        capabilities
    }
}

pub(super) struct TcpRxToken(Vec<u8>);

impl RxToken for TcpRxToken {
    fn consume<R, F>(self, consume: F) -> R
    where
        F: FnOnce(&[u8]) -> R,
    {
        consume(&self.0)
    }
}

pub(super) struct TcpTxToken<'a> {
    permit: Permit<'a, Vec<u8>>,
}

impl TxToken for TcpTxToken<'_> {
    fn consume<R, F>(self, size: usize, consume: F) -> R
    where
        F: FnOnce(&mut [u8]) -> R,
    {
        let mut packet = vec![0; size];
        let result = consume(&mut packet);
        self.permit.send(packet);
        result
    }
}

pub(super) fn create_interface(device: &mut TcpVirtualDevice) -> io::Result<Interface> {
    let mut config = InterfaceConfig::new(HardwareAddress::Ip);
    config.random_seed = rand::random();
    let mut interface = Interface::new(config, device, Instant::now());
    interface.update_ip_addrs(|addresses| {
        addresses
            .push(IpCidr::new(
                IpAddress::Ipv4(Ipv4Address::new(0, 0, 0, 1)),
                0,
            ))
            .expect("one IPv4 interface address fits");
        addresses
            .push(IpCidr::new(
                IpAddress::Ipv6(Ipv6Address::new(0, 0, 0, 0, 0, 0, 0, 1)),
                0,
            ))
            .expect("one IPv6 interface address fits");
    });
    interface
        .routes_mut()
        .add_default_ipv4_route(Ipv4Address::new(0, 0, 0, 1))
        .map_err(io::Error::other)?;
    interface
        .routes_mut()
        .add_default_ipv6_route(Ipv6Address::new(0, 0, 0, 0, 0, 0, 0, 1))
        .map_err(io::Error::other)?;
    interface.set_any_ip(true);
    Ok(interface)
}
