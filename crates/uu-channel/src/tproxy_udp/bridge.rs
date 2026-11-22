use std::net::SocketAddr;

use tokio::net::UdpSocket;
use tokio::sync::Mutex;
use uu_proto::udp_codec::{ReplayWindow, TproxyUdpDatagram, TproxyUdpPacket};

use crate::error::ChannelError;

const MAX_UDP_DATAGRAM: usize = u16::MAX as usize;

pub struct TproxyUdpBridge {
    socket: UdpSocket,
    replay: ReplayWindow,
    receive_buffer: Mutex<Vec<u8>>,
}

impl TproxyUdpBridge {
    /// Bind a local UDP socket and connect it to an explicit remote endpoint.
    pub async fn bind(local: SocketAddr, peer: SocketAddr) -> Result<Self, ChannelError> {
        let socket = uu_net::bind_udp_socket_for(local, peer)
            .await
            .map_err(ChannelError::TproxyUdpIo)?;
        socket
            .connect(peer)
            .await
            .map_err(ChannelError::TproxyUdpIo)?;
        Ok(Self {
            socket,
            replay: ReplayWindow::new(),
            receive_buffer: Mutex::new(vec![0; MAX_UDP_DATAGRAM]),
        })
    }

    pub fn local_addr(&self) -> Result<SocketAddr, ChannelError> {
        self.socket.local_addr().map_err(ChannelError::TproxyUdpIo)
    }

    pub async fn send(&self, packet: &TproxyUdpPacket) -> Result<(), ChannelError> {
        let encoded = packet.encode().map_err(ChannelError::TproxyUdpProtocol)?;
        self.socket
            .send(&encoded)
            .await
            .map_err(ChannelError::TproxyUdpIo)?;
        Ok(())
    }

    /// Receive one native datagram while keeping control/timestamp packets
    /// distinct from MC data. Duplicate MC data packets are skipped; control
    /// and unknown packets are returned to the caller for a separate handler.
    pub async fn recv_datagram(&mut self) -> Result<TproxyUdpDatagram, ChannelError> {
        loop {
            let datagram = self.receive_datagram().await?;
            match &datagram {
                TproxyUdpDatagram::Data(packet) if !self.replay.accept(packet.sequence) => {
                    continue;
                }
                _ => return Ok(datagram),
            }
        }
    }

    /// Receive one native datagram without advancing this bridge's replay
    /// window. A caller that multiplexes several CIDs must validate the
    /// association before applying replay to the matching flow.
    pub async fn recv_datagram_unchecked(&self) -> Result<TproxyUdpDatagram, ChannelError> {
        self.receive_datagram().await
    }

    async fn receive_datagram(&self) -> Result<TproxyUdpDatagram, ChannelError> {
        let mut buffer = self.receive_buffer.lock().await;
        let read = self
            .socket
            .recv(&mut buffer)
            .await
            .map_err(ChannelError::TproxyUdpIo)?;
        TproxyUdpDatagram::decode(&buffer[..read]).map_err(ChannelError::TproxyUdpProtocol)
    }
}
