use super::*;

#[test]
fn authenticated_frame_uses_the_confirmed_xor_wire_vector() {
    let key = 0x5a;
    let encoded = TproxyFrame::new(0x20, 2, b"payload".to_vec())
        .encode()
        .unwrap();
    let mut wire = encoded.to_vec();
    xor_authenticated_frame(&mut wire, key).unwrap();

    assert_eq!(
        wire,
        [0x20, 0x00, 0x08, 0x58, 0x2a, 0x3b, 0x23, 0x36, 0x35, 0x3b, 0x3e,]
    );
}

#[test]
fn authenticated_codec_accepts_a_frame_fragmented_at_every_byte() {
    let expected = TproxyFrame::new(0x20, 2, b"payload".to_vec());
    let mut wire = expected.encode().unwrap().to_vec();
    xor_authenticated_frame(&mut wire, 0x5a).unwrap();

    let mut codec = TproxyFrameCodec::new();
    let mut frames = Vec::new();
    for byte in wire {
        frames.extend(codec.feed_authenticated(&[byte], 0x5a).unwrap());
    }

    assert_eq!(frames, vec![expected]);
    assert_eq!(codec.buffered_len(), 0);
}

#[test]
fn zero_xor_key_preserves_the_frame() {
    let original = TproxyFrame::new(1, 0, b"plain".to_vec()).encode().unwrap();
    let mut encoded = original.to_vec();
    xor_authenticated_frame(&mut encoded, 0).unwrap();
    assert_eq!(encoded, original);
}

#[test]
fn codec_handles_empty_body_max_body_and_multiple_frames() {
    let empty = TproxyFrame::new(1, 0, Vec::new()).encode().unwrap();
    assert_eq!(empty.len(), TPROXY_FRAME_HEADER_LEN);

    let maximum = TproxyFrame::new(1, 0, vec![0; u16::MAX as usize - 1])
        .encode()
        .unwrap();
    assert_eq!(maximum.len(), TPROXY_FRAME_MAX_LEN);
    assert!(matches!(
        TproxyFrame::new(1, 0, vec![0; u16::MAX as usize]).encode(),
        Err(TproxyFrameError::LengthOutOfRange(_))
    ));

    let first = TproxyFrame::new(1, 0, b"a".to_vec()).encode().unwrap();
    let second = TproxyFrame::new(2, 0, b"b".to_vec()).encode().unwrap();
    let mut wire = first.to_vec();
    wire.extend_from_slice(&second);
    let mut codec = TproxyFrameCodec::new();
    let frames = codec.feed(&wire).unwrap();
    assert_eq!(frames.len(), 2);
    assert_eq!(frames[0].body, bytes::Bytes::from_static(b"a"));
    assert_eq!(frames[1].body, bytes::Bytes::from_static(b"b"));
}

#[test]
fn decode_rejects_every_truncated_prefix() {
    let encoded = TproxyFrame::new(1, 0, b"body".to_vec()).encode().unwrap();
    for length in 0..encoded.len() {
        assert!(TproxyFrame::decode(&encoded[..length]).is_err());
    }
}

#[test]
fn raw_header_codec_preserves_the_complete_tproxy_header_boundary() {
    let frame = TproxyHeaderFrame::new(0x11, b"udp-body".to_vec());
    let encoded = frame.encode(Some(0x5a)).unwrap();
    assert_eq!(&encoded[..3], &[0x11, 0, 8]);

    let mut codec = TproxyHeaderFrameCodec::new(Some(0x5a));
    assert!(codec.feed(&encoded[..2]).unwrap().is_empty());
    let frames = codec.feed(&encoded[2..]).unwrap();
    assert_eq!(frames, vec![frame]);
    assert_eq!(frames[0].encode(None).unwrap()[..3], encoded[..3]);
}

#[test]
fn raw_header_rejects_trailing_bytes_and_oversized_body() {
    assert!(matches!(
        TproxyHeaderFrame::decode(&[0x11, 0, 1, 1, 2], None),
        Err(TproxyHeaderFrameError::LengthMismatch { .. })
    ));
    assert!(matches!(
        TproxyHeaderFrame::new(0x11, vec![0; u16::MAX as usize + 1]).encode(None),
        Err(TproxyHeaderFrameError::PayloadTooLarge(_))
    ));
}

#[test]
fn outer_codec_rejects_zero_declared_length_as_soon_as_prefix_arrives() {
    let mut codec = TproxyFrameCodec::new();
    assert!(matches!(
        codec.feed(&[0x01, 0x00, 0x00]),
        Err(TproxyFrameError::LengthOutOfRange(0))
    ));
}
