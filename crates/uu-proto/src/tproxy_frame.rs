pub use super::tproxy_header::{TproxyHeaderFrame, TproxyHeaderFrameCodec, TproxyHeaderFrameError};

pub const TPROXY_FRAME_HEADER_LEN: usize = 4;
pub const TPROXY_FRAME_MAX_LEN: usize = u16::MAX as usize + 3;
pub const TPROXY_HEADER_FRAME_LEN: usize = 3;

mod outer;

pub use outer::*;

#[cfg(test)]
mod tests;
