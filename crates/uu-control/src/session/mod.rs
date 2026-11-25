use std::collections::VecDeque;
use std::sync::Arc;

use tokio::net::TcpStream;
use tokio_rustls::client::TlsStream;

use uu_proto::frame::{Frame, FrameCodec};

use crate::config::{ControlConfig, VirtualDevice};

mod connection;
mod events;

const UU_CONTROL_SERVER_NAME: &str = "rglg.uu.netease.com";
const UU_CONTROL_SERVER_PORT: u16 = 443;
const CONTROL_SETUP_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(8);

pub struct ControlConnection {
    config: ControlConfig,
    stream: TlsStream<TcpStream>,
    codec: FrameCodec,
    pending: VecDeque<Frame>,
    pub virtual_device: VirtualDevice,
    current_acc: Option<Arc<crate::acc::AccSnapshot>>,
    current_bound_user: Option<Arc<crate::acc::BoundUserSnapshot>>,
    bound: Option<bool>,
    device_online: bool,
}

#[derive(Clone)]
pub enum ControlEvent {
    EchoReply,
    AccUpdated(Arc<crate::acc::AccSnapshot>),
    BoundUserUpdated(Arc<crate::acc::BoundUserSnapshot>),
    StopAcc,
    BoundChanged(bool),
    Unknown(u32),
}
