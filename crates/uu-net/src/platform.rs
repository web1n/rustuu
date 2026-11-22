#[cfg(target_os = "linux")]
#[path = "platform/linux/mod.rs"]
mod implementation;

#[cfg(not(target_os = "linux"))]
#[path = "platform/non_linux.rs"]
mod implementation;

pub use implementation::{bind_udp_socket_for, reqwest_client_for_url};
pub(crate) use implementation::{connect_tcp_address, current_egress_v4, interface_name};
