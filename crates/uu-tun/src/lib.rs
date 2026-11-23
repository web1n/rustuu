//! Shared, platform-independent building blocks for RustUU's TUN data plane.
//!
//! This crate deliberately does not configure system routes or request elevated
//! privileges. `MemoryPacketDevice` makes packet processing testable on every
//! host, while `TunDevice` is the OS-backed `tun-rs` adapter.

mod device;
mod flow;
mod memory;
mod tcp_stack;

pub use device::{PacketDevice, TunConfig, TunDevice, TunInterfaceName};
pub use flow::{FlowTableConfigError, TunFlowKey, TunFlowProtocol, TunFlowTable, TunFlowTarget};
pub use memory::MemoryPacketDevice;
pub use tcp_stack::{TcpListener, TcpRunner, TcpStream, MAX_TCP_CONNECTIONS};
