use super::*;
use bytes::Bytes;
use tokio::net::UdpSocket;
use uu_proto::udp_codec::{TproxyUdpDatagram, TproxyUdpPacket};

fn packet(sequence: u32) -> TproxyUdpPacket {
    TproxyUdpPacket {
        field2: 1,
        field6: 2,
        field11: [3, 4, 5, 6],
        field15: [7, 8],
        sequence,
        timestamp: None,
        payload: Bytes::from_static(b"loopback"),
    }
}

#[tokio::test]
async fn loopback_send_receive_and_replay_filter() {
    let server = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let mut bridge =
        TproxyUdpBridge::bind("127.0.0.1:0".parse().unwrap(), server.local_addr().unwrap())
            .await
            .unwrap();

    let first = packet(9);
    bridge.send(&first).await.unwrap();
    let mut wire = [0u8; 1500];
    let (read, source) = server.recv_from(&mut wire).await.unwrap();
    assert_eq!(TproxyUdpPacket::decode(&wire[..read]).unwrap(), first);

    server.send_to(&wire[..read], source).await.unwrap();
    assert_eq!(
        bridge.recv_datagram().await.unwrap(),
        TproxyUdpDatagram::Data(first)
    );

    server.send_to(&wire[..read], source).await.unwrap();
    let second = packet(10).encode().unwrap();
    server.send_to(&second, source).await.unwrap();
    assert_eq!(
        bridge.recv_datagram().await.unwrap(),
        TproxyUdpDatagram::Data(packet(10))
    );
}

#[tokio::test]
async fn datagram_receive_preserves_control_kind() {
    let server = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let mut bridge =
        TproxyUdpBridge::bind("127.0.0.1:0".parse().unwrap(), server.local_addr().unwrap())
            .await
            .unwrap();
    let raw = [0x00, 0x20, 0x11, 0x22, 0x33, 0x44, 0xaa];
    server
        .send_to(&raw, bridge.local_addr().unwrap())
        .await
        .unwrap();
    assert_eq!(
        bridge.recv_datagram().await.unwrap(),
        TproxyUdpDatagram::Control {
            marker: [0, 0x20],
            bridge_field: 0x1122_3344,
            payload: Bytes::from_static(&[0xaa]),
        }
    );
}
