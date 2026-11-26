#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct UdpCid(u16);

impl UdpCid {
    pub(crate) const fn new(value: u16) -> Self {
        Self(value)
    }

    pub(crate) const fn get(self) -> u16 {
        self.0
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct BridgeId(u32);

impl BridgeId {
    pub(crate) const fn new(value: u32) -> Self {
        Self(value)
    }

    pub(crate) const fn get(self) -> u32 {
        self.0
    }
}

/// Allocate a router-compatible UDP channel identifier.
///
/// The router first tries the caller's local source port verbatim. Only when
/// that value is already in use does it scan from `0x401`.
pub(crate) fn allocate_cid_value<F>(source_port: u16, mut is_used: F) -> Option<u16>
where
    F: FnMut(u16) -> bool,
{
    if !is_used(source_port) {
        return Some(source_port);
    }

    let mut candidate = 0x401u16;
    loop {
        if !is_used(candidate) {
            return Some(candidate);
        }
        if candidate == u16::MAX {
            return None;
        }
        candidate = candidate.saturating_add(1);
    }
}
