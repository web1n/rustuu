use std::io;

use async_trait::async_trait;
use bytes::Bytes;
use tokio::sync::{mpsc, Mutex};

use crate::PacketDevice;

/// One endpoint of an in-memory packet-device pair.
///
/// Packets sent by one endpoint are received, with their packet boundaries
/// preserved, by the other endpoint.
pub struct MemoryPacketDevice {
    sender: mpsc::Sender<Bytes>,
    receiver: Mutex<mpsc::Receiver<Bytes>>,
}

impl MemoryPacketDevice {
    pub fn pair(capacity: usize) -> io::Result<(Self, Self)> {
        if capacity == 0 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "memory packet queue capacity must be greater than zero",
            ));
        }

        let (left_sender, left_receiver) = mpsc::channel(capacity);
        let (right_sender, right_receiver) = mpsc::channel(capacity);

        Ok((
            Self {
                sender: left_sender,
                receiver: Mutex::new(right_receiver),
            },
            Self {
                sender: right_sender,
                receiver: Mutex::new(left_receiver),
            },
        ))
    }
}

#[async_trait]
impl PacketDevice for MemoryPacketDevice {
    async fn recv_packet(&self, buffer: &mut [u8]) -> io::Result<usize> {
        let packet = self
            .receiver
            .lock()
            .await
            .recv()
            .await
            .ok_or_else(|| io::Error::new(io::ErrorKind::BrokenPipe, "packet peer closed"))?;

        if packet.len() > buffer.len() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "packet exceeds receive buffer",
            ));
        }

        buffer[..packet.len()].copy_from_slice(&packet);
        Ok(packet.len())
    }

    async fn send_packet(&self, packet: &[u8]) -> io::Result<usize> {
        self.sender
            .send(Bytes::copy_from_slice(packet))
            .await
            .map_err(|_| io::Error::new(io::ErrorKind::BrokenPipe, "packet peer closed"))?;
        Ok(packet.len())
    }
}

#[cfg(test)]
mod tests {
    use std::io;

    use super::MemoryPacketDevice;
    use crate::PacketDevice;

    #[tokio::test]
    async fn packet_pair_preserves_packet_boundaries_and_contents() {
        let (left, right) = MemoryPacketDevice::pair(2).unwrap();
        left.send_packet(b"first packet").await.unwrap();
        left.send_packet(b"second").await.unwrap();

        let mut buffer = [0; 32];
        let first_size = right.recv_packet(&mut buffer).await.unwrap();
        assert_eq!(&buffer[..first_size], b"first packet");

        let second_size = right.recv_packet(&mut buffer).await.unwrap();
        assert_eq!(&buffer[..second_size], b"second");
    }

    #[tokio::test]
    async fn full_packet_queue_backpressures_sender_until_receiver_drains() {
        let (left, right) = MemoryPacketDevice::pair(1).unwrap();
        left.send_packet(b"first").await.unwrap();

        let second_send = left.send_packet(b"second");
        tokio::pin!(second_send);
        assert!(
            tokio::time::timeout(std::time::Duration::from_millis(10), &mut second_send)
                .await
                .is_err()
        );

        let mut buffer = [0; 16];
        let first_size = right.recv_packet(&mut buffer).await.unwrap();
        assert_eq!(&buffer[..first_size], b"first");

        assert_eq!(second_send.await.unwrap(), b"second".len());
        let second_size = right.recv_packet(&mut buffer).await.unwrap();
        assert_eq!(&buffer[..second_size], b"second");
    }

    #[tokio::test]
    async fn receive_rejects_a_packet_that_does_not_fit() {
        let (left, right) = MemoryPacketDevice::pair(1).unwrap();
        left.send_packet(b"too large").await.unwrap();

        let error = right.recv_packet(&mut [0; 3]).await.unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::InvalidData);
    }

    #[test]
    fn pair_requires_a_bounded_nonempty_queue() {
        let error = MemoryPacketDevice::pair(0).err().unwrap();
        assert_eq!(error.kind(), io::ErrorKind::InvalidInput);
    }
}
