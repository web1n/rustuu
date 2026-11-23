//! Explicit-endpoint native TPROXY UDP transport.

mod bridge;

#[cfg(test)]
mod tests;

pub use bridge::TproxyUdpBridge;
