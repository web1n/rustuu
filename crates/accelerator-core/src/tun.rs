#[cfg(target_os = "linux")]
#[path = "platform/linux/tun.rs"]
mod platform_tun;

#[cfg(not(target_os = "linux"))]
#[path = "platform/non_linux/tun.rs"]
mod platform_tun;

pub(crate) use platform_tun::TunTunnel;
pub use platform_tun::TUN_SUPPORTED;
