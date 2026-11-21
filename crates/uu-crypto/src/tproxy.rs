use std::net::Ipv4Addr;

use md5::{Digest, Md5};

/// Derive the 16-byte AES-128-GCM key used by the TPROXY authentication path.
///
/// `port` is the ordinary host-order port. Callers that read the router's
/// network-order field must normalize it before calling this function.
pub fn derive_key(peer: Ipv4Addr, port: u16) -> [u8; 16] {
    let input = format!("{peer}:{port}");
    Md5::digest(input.as_bytes()).into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn derives_the_confirmed_md5_key_vector() {
        assert_eq!(
            derive_key(Ipv4Addr::new(192, 0, 2, 1), 12345),
            [
                0xe9, 0x3c, 0x20, 0xa8, 0x79, 0x26, 0x39, 0xe9, 0x6e, 0x19, 0xa5, 0xcb, 0x23, 0x54,
                0x98, 0x21,
            ]
        );
    }
}
