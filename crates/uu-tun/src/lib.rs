//! Shared, platform-independent building blocks for RustUU's TUN data plane.
//!
//! This crate deliberately does not configure system routes or request elevated
//! privileges. `MemoryPacketDevice` makes packet processing testable on every
//! host, while `TunDevice` is the OS-backed `tun-rs` adapter.

mod flow;

pub use flow::{FlowTableConfigError, TunFlowKey, TunFlowProtocol, TunFlowTable, TunFlowTarget};
