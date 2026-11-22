use bytes::Bytes;

use super::{
    UdpChannelBody, UdpChannelExtension, UdpOverTcpCodec, UdpOverTcpError, UdpOverTcpFrame,
    UDP_OVER_TCP_MAX_FRAME,
};

#[test]
fn body_round_trips_with_raw_channel_id_and_extension() {
    let body = UdpChannelBody {
        session_marker: 0x0102_0304,
        target_ipv4: [1, 1, 1, 1],
        target_port: 53,
        channel_id: Some(0x1234),
        extension: Some(UdpChannelExtension {
            channel_sequence: 7,
            header_sequence: 9,
        }),
        payload: Bytes::from_static(b"dns"),
    };

    let encoded = body.encode(false).unwrap();
    let decoded = UdpChannelBody::decode(&encoded, false, true).unwrap();

    assert_eq!(decoded, body);
}

#[test]
fn codec_handles_fragmented_and_multiple_frames() {
    let first = UdpOverTcpFrame::new(0x1201, Bytes::from_static(b"one"));
    let second = UdpOverTcpFrame::new(0x1202, Bytes::from_static(b"two"));
    let first_bytes = first.encode().unwrap();
    let second_bytes = second.encode().unwrap();
    let mut codec = UdpOverTcpCodec::new();

    assert!(codec.feed(&first_bytes[..2]).unwrap().is_empty());
    assert_eq!(codec.feed(&first_bytes[2..]).unwrap(), vec![first.clone()]);

    let mut combined = first_bytes.to_vec();
    combined.extend_from_slice(&second_bytes);
    assert_eq!(codec.feed(&combined).unwrap(), vec![first, second]);
}

#[test]
fn frame_uses_big_endian_length_and_little_endian_channel_id() {
    let frame = UdpOverTcpFrame::new(0x1234, Bytes::from_static(b"abc"));
    assert_eq!(
        &frame.encode().unwrap()[..],
        &[0x00, 0x07, 0x34, 0x12, b'a', b'b', b'c']
    );
}

#[test]
fn codec_handles_a_frame_fragmented_one_byte_at_a_time() {
    let frame = UdpOverTcpFrame::new(0x1234, Bytes::from_static(b"fragmented"));
    let wire = frame.encode().unwrap();
    let mut codec = UdpOverTcpCodec::new();
    let mut frames = Vec::new();

    for (index, byte) in wire.iter().enumerate() {
        frames.extend(codec.feed(&[*byte]).unwrap());
        let expected_buffered = if index + 1 == wire.len() {
            0
        } else {
            index + 1
        };
        assert_eq!(codec.buffered_len(), expected_buffered);
    }

    assert_eq!(frames, vec![frame]);
}

#[test]
fn codec_rejects_lengths_below_header_and_above_limit() {
    for declared in [0, 1, 2, 3, UDP_OVER_TCP_MAX_FRAME + 1] {
        let prefix = (declared as u16).to_be_bytes();
        let mut codec = UdpOverTcpCodec::new();
        assert!(matches!(
            codec.feed(&prefix),
            Err(UdpOverTcpError::LengthOutOfRange(_))
        ));
    }
}

#[test]
fn raw_body_requires_a_channel_id() {
    let body = UdpChannelBody {
        session_marker: 1,
        target_ipv4: [127, 0, 0, 1],
        target_port: 53,
        channel_id: None,
        extension: None,
        payload: Bytes::new(),
    };

    assert_eq!(body.encode(false), Err(UdpOverTcpError::MissingChannelId));
}

#[test]
fn body_decoder_checks_base_and_extension_boundaries() {
    assert_eq!(
        UdpChannelBody::decode(&[0; 11], false, false),
        Err(UdpOverTcpError::BodyTooShort {
            needed: 12,
            actual: 11,
        })
    );
    assert_eq!(
        UdpChannelBody::decode(&[0; 17], false, true),
        Err(UdpOverTcpError::InvalidExtensionMarker(0))
    );

    let mut extended = vec![0; 17];
    extended[12] = 0x80;
    assert_eq!(
        UdpChannelBody::decode(&extended, false, true)
            .unwrap()
            .extension,
        Some(UdpChannelExtension {
            channel_sequence: 0,
            header_sequence: 0,
        })
    );
}
