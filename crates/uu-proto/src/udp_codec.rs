use bytes::Bytes;
use thiserror::Error;

pub use super::tproxy_fallback::TproxyTcpFallbackUdpFrame;

pub const TPROXY_UDP_MC_HEADER_LEN: usize = 21;
pub const TPROXY_UDP_MC_TS_HEADER_LEN: usize = 23;
pub const TPROXY_INNER_UDP_HEADER_LEN: usize = 14;

/// The common flow fields shared by native UDP, TCP fallback and the router's
/// `0x11` inner frame. Address and port stay in their observed raw byte form;
/// a platform adapter must perform any host/network-order normalization at its
/// boundary after the remaining endian branch is confirmed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UdpFlow {
    pub cid: u32,
    pub peer_addr: [u8; 4],
    pub peer_port: [u8; 2],
    pub payload: Bytes,
}

/// The router's 32-bit anti-replay window used by all four UDP codecs.
///
/// This deliberately preserves the ARM64 implementation's unsigned
/// comparisons and five-bit shift behavior, including its lack of sequence
/// number wraparound handling.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct ReplayWindow {
    mask: u32,
    base: u32,
}

impl ReplayWindow {
    pub fn new() -> Self {
        Self::default()
    }

    /// Returns true when `sequence` is accepted, false for a duplicate or old
    /// packet. The router's native helper returns the inverse convention.
    pub fn accept(&mut self, sequence: u32) -> bool {
        if sequence < self.base {
            return false;
        }

        let delta = sequence - self.base;
        if delta > 31 {
            let new_base = sequence - 31;
            let advance = new_base - self.base;
            self.mask = self.mask.wrapping_shr(advance & 31) | 0x8000_0000;
            self.base = new_base;
            return true;
        }

        if delta == 31 && self.base != 0 {
            return false;
        }

        let bit = 1u32 << delta;
        if self.mask & bit != 0 {
            return false;
        }
        self.mask |= bit;
        true
    }

    pub fn base(&self) -> u32 {
        self.base
    }

    pub fn mask(&self) -> u32 {
        self.mask
    }
}

#[derive(Debug, Error, PartialEq, Eq)]
pub enum UdpCodecError {
    #[error("UDP codec length overflow")]
    LengthOverflow,
    #[error("UDP codec packet is too short: need {needed}, got {actual}")]
    TooShort { needed: usize, actual: usize },
    #[error(
        "UDP codec payload is too large for a {header_len}-byte header: got {actual}, maximum {maximum}"
    )]
    PayloadTooLarge {
        header_len: usize,
        actual: usize,
        maximum: usize,
    },
    #[error("invalid proxy UDP marker: {0:?}")]
    InvalidProxyMarker([u8; 2]),
    #[error("invalid TPROXY UDP marker: {0:?}")]
    InvalidTproxyMarker([u8; 2]),
    #[error("invalid TPROXY UDP flag {0}")]
    InvalidTproxyFlag(u8),
    #[error("invalid TPROXY inner UDP marker 0x{0:02x}")]
    InvalidInnerMarker(u8),
    #[error("invalid TPROXY inner UDP type {0}")]
    InvalidInnerType(u8),
    #[error("TPROXY inner UDP length mismatch: declared {declared}, got {actual}")]
    InnerLengthMismatch { declared: usize, actual: usize },
}

mod tproxy_udp;

pub use tproxy_udp::{TproxyUdpDatagram, TproxyUdpPacket};

#[cfg(test)]
mod tests;
