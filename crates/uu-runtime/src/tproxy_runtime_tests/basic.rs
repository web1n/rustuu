use super::*;

#[tokio::test]
async fn target_ipv4_accepts_ipv4_and_rejects_ipv6() {
    assert_eq!(
        target_ipv4(&Endpoint {
            host: "192.0.2.1".into(),
            port: 443,
        })
        .await
        .unwrap(),
        Ipv4Addr::new(192, 0, 2, 1)
    );
    assert!(target_ipv4(&Endpoint {
        host: "2001:db8::1".into(),
        port: 443,
    })
    .await
    .is_err());
}

#[test]
fn quality_timestamp_is_a_wire_sized_monotonic_millisecond_value() {
    let first = quality_timestamp_millis();
    std::thread::sleep(std::time::Duration::from_millis(1));
    let second = quality_timestamp_millis();
    // Wrapping is expected after the 16-bit wire counter rolls over; in
    // the ordinary case the second sample is at or after the first.
    assert!(second == first || second.wrapping_sub(first) < 0x8000);
}
