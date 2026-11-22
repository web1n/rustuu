use bytes::Bytes;

use super::*;

fn packet(timestamp: Option<u16>) -> TproxyUdpPacket {
    TproxyUdpPacket {
        field2: 0x1122_3344,
        field6: 0x5566_7788,
        field11: [1, 2, 3, 4],
        field15: [5, 6],
        sequence: 9,
        timestamp,
        payload: Bytes::from_static(b"udp-payload"),
    }
}

#[test]
fn tproxy_mc_round_trips_normal_and_timestamp_headers() {
    for timestamp in [None, Some(0x1234)] {
        let original = packet(timestamp);
        let encoded = original.encode().unwrap();
        let header_len = if timestamp.is_some() {
            TPROXY_UDP_MC_TS_HEADER_LEN
        } else {
            TPROXY_UDP_MC_HEADER_LEN
        };
        let expected_len = header_len + original.payload.len();
        assert_eq!(encoded.len(), expected_len);
        assert_eq!(TproxyUdpPacket::decode(&encoded).unwrap(), original);
    }
}

#[test]
fn tproxy_mc_matches_fixed_wire_vectors() {
    let normal = packet(None).encode().unwrap();
    let mut expected = vec![
        0x00, 0x17, 0x11, 0x22, 0x33, 0x44, 0x55, 0x66, 0x77, 0x88, 0x01, 0x01, 0x02, 0x03, 0x04,
        0x05, 0x06, 0x00, 0x00, 0x00, 0x09,
    ];
    expected.extend_from_slice(b"udp-payload");
    assert_eq!(&normal[..], &expected);

    let timestamp = packet(Some(0x1234)).encode().unwrap();
    expected[1] = 0x19;
    expected.splice(21..21, [0x12, 0x34]);
    assert_eq!(&timestamp[..], &expected);
}

#[test]
fn tcp_fallback_frame_matches_router_16bit_channel_wire_vector() {
    let frame = TproxyTcpFallbackUdpFrame {
        cid: 0x4321,
        peer_addr: [192, 0, 2, 1],
        peer_port: [0x1b, 0x58],
        payload: Bytes::from_static(b"abc"),
    };
    let expected = [
        0x11, 0x00, 0x0e, 0x43, 0x21, 0x00, 0x00, 0x01, 192, 0, 2, 1, 0x1b, 0x58, b'a', b'b', b'c',
    ];
    let encoded = frame.encode().unwrap();
    assert_eq!(&encoded[..], &expected);
    assert_eq!(TproxyTcpFallbackUdpFrame::decode(&encoded).unwrap(), frame);
}

#[test]
fn native_packet_can_be_projected_to_the_common_flow() {
    let original = packet(None);
    let flow = original.flow();
    let rebuilt = TproxyUdpPacket::from_flow(&flow, original.field2, original.sequence, None);
    assert_eq!(rebuilt, original);
}

#[test]
fn tproxy_decode_is_safe_for_every_short_prefix() {
    let encoded = packet(Some(0x1234)).encode().unwrap();
    for length in 0..TPROXY_UDP_MC_TS_HEADER_LEN {
        assert!(TproxyUdpPacket::decode(&encoded[..length]).is_err());
    }
    for length in TPROXY_UDP_MC_TS_HEADER_LEN..encoded.len() {
        let mut expected = packet(Some(0x1234));
        expected.payload = Bytes::copy_from_slice(&encoded[TPROXY_UDP_MC_TS_HEADER_LEN..length]);
        assert_eq!(
            TproxyUdpPacket::decode(&encoded[..length]).unwrap(),
            expected
        );
    }
}

#[test]
fn tproxy_mc_rejects_wrong_marker_and_flag() {
    let mut marker = packet(None).encode().unwrap().to_vec();
    marker[1] = 0x18;
    assert!(matches!(
        TproxyUdpPacket::decode(&marker),
        Err(UdpCodecError::InvalidTproxyMarker([0, 0x18]))
    ));

    let mut flag = packet(None).encode().unwrap().to_vec();
    flag[10] = 2;
    assert_eq!(
        TproxyUdpPacket::decode(&flag),
        Err(UdpCodecError::InvalidTproxyFlag(2))
    );
}

#[test]
fn datagram_decoder_separates_control_and_unknown_packets() {
    assert_eq!(
        TproxyUdpDatagram::decode(&[0, 0x10, 0xaa, 0xbb, 0xcc, 0xdd, 1, 2]).unwrap(),
        TproxyUdpDatagram::Control {
            marker: [0, 0x10],
            bridge_field: 0xaabb_ccdd,
            payload: Bytes::from_static(&[1, 2]),
        }
    );
    assert_eq!(
        TproxyUdpDatagram::decode(&[0xaa, 0xbb, 3]).unwrap(),
        TproxyUdpDatagram::Unknown {
            marker: [0xaa, 0xbb],
            payload: Bytes::from_static(&[3]),
        }
    );
    assert!(matches!(
        TproxyUdpDatagram::decode(&[0]),
        Err(UdpCodecError::TooShort { needed: 2, .. })
    ));
    assert!(matches!(
        TproxyUdpDatagram::decode(&[0, 0x10, 1, 2]),
        Err(UdpCodecError::TooShort { needed: 6, .. })
    ));
}

#[test]
fn replay_window_rejects_duplicates_and_old_sequences() {
    let mut window = ReplayWindow::new();
    assert!(window.accept(10));
    assert!(!window.accept(10));
    assert!(window.accept(11));
    assert!(window.accept(50));
    assert!(!window.accept(18));
    assert!(!window.accept(10));
    assert_eq!(window.base(), 19);
}

#[test]
fn tproxy_codec_rejects_payloads_over_the_udp_limit() {
    let maximum = u16::MAX as usize - TPROXY_UDP_MC_HEADER_LEN;
    let mut packet = packet(None);
    packet.payload = Bytes::from(vec![0; maximum]);
    assert_eq!(packet.encode().unwrap().len(), u16::MAX as usize);
    packet.payload = Bytes::from(vec![0; maximum + 1]);
    assert!(matches!(
        packet.encode(),
        Err(UdpCodecError::PayloadTooLarge {
            header_len: TPROXY_UDP_MC_HEADER_LEN,
            ..
        })
    ));
}

#[test]
fn tcp_fallback_decoder_rejects_invalid_marker_type_and_declared_length() {
    let valid = TproxyTcpFallbackUdpFrame {
        cid: 0x1234,
        peer_addr: [192, 0, 2, 1],
        peer_port: [0x1b, 0x58],
        payload: Bytes::from_static(b"x"),
    }
    .encode()
    .unwrap();

    let mut wrong_marker = valid.to_vec();
    wrong_marker[0] = 0x10;
    assert_eq!(
        TproxyTcpFallbackUdpFrame::decode(&wrong_marker),
        Err(UdpCodecError::InvalidInnerMarker(0x10))
    );

    let mut wrong_type = valid.to_vec();
    wrong_type[7] = 2;
    assert_eq!(
        TproxyTcpFallbackUdpFrame::decode(&wrong_type),
        Err(UdpCodecError::InvalidInnerType(2))
    );

    let mut wrong_length = valid.to_vec();
    wrong_length[2] += 1;
    assert!(matches!(
        TproxyTcpFallbackUdpFrame::decode(&wrong_length),
        Err(UdpCodecError::InnerLengthMismatch { .. })
    ));
}

#[test]
fn tcp_fallback_frame_accepts_the_maximum_udp_payload() {
    let maximum = u16::MAX as usize - TPROXY_INNER_UDP_HEADER_LEN;
    let frame = TproxyTcpFallbackUdpFrame {
        cid: u16::MAX,
        peer_addr: [203, 0, 113, 7],
        peer_port: [0xff, 0xff],
        payload: Bytes::from(vec![0xa5; maximum]),
    };

    let encoded = frame.encode().unwrap();
    assert_eq!(encoded.len(), u16::MAX as usize);
    assert_eq!(TproxyTcpFallbackUdpFrame::decode(&encoded).unwrap(), frame);
}
