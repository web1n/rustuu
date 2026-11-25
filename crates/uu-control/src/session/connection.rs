use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::time::{timeout, Duration};
use tokio_rustls::rustls::pki_types::ServerName;

use uu_net::connect_tcp;
use uu_proto::frame::{Frame, DEFAULT_MAX_FRAME};

use crate::acc::AccSnapshot;
use crate::config::{ControlConfig, VirtualDevice};
use crate::error::ControlError;
use crate::messages::{self, MessageType};
use crate::tls::{load_whoami, tls_connector};

use super::{
    ControlConnection, CONTROL_SETUP_TIMEOUT, UU_CONTROL_SERVER_NAME, UU_CONTROL_SERVER_PORT,
};

impl ControlConnection {
    pub async fn connect(config: ControlConfig) -> Result<Self, ControlError> {
        timeout(CONTROL_SETUP_TIMEOUT, Self::connect_inner(config))
            .await
            .map_err(|_| ControlError::ConnectTimeout)?
    }

    async fn connect_inner(config: ControlConfig) -> Result<Self, ControlError> {
        let whoami = load_whoami().await?;
        let virtual_device =
            VirtualDevice::from_router_mac(&config.router_mac, &config.router_hostname)?;
        let stream = connect_tcp(
            UU_CONTROL_SERVER_NAME,
            UU_CONTROL_SERVER_PORT,
            Duration::from_secs(3),
        )
        .await?;
        let name = ServerName::try_from(UU_CONTROL_SERVER_NAME)
            .map_err(|_| ControlError::InvalidServerName)?;
        let stream = tls_connector()
            .connect(name, stream)
            .await
            .map_err(|error| ControlError::Tls(error.to_string()))?;
        let mut connection = Self {
            config,
            stream,
            codec: uu_proto::frame::FrameCodec::new(DEFAULT_MAX_FRAME),
            pending: std::collections::VecDeque::new(),
            virtual_device,
            current_acc: None,
            current_bound_user: None,
            bound: None,
            device_online: false,
        };
        connection
            .send_frame(messages::check_bound(&connection.config)?)
            .await?;
        connection.wait_for(MessageType::CheckBoundReply).await?;
        connection
            .send_frame(messages::connect(
                &connection.config,
                &connection.virtual_device,
                whoami,
            )?)
            .await?;
        connection.wait_for(MessageType::ConnectReply).await?;
        connection.send_device_list().await?;
        Ok(connection)
    }

    pub async fn send_device_list(&mut self) -> Result<(), ControlError> {
        self.send_frame(messages::device_list(
            &self.config,
            &self.virtual_device,
            self.device_online,
        )?)
        .await
    }

    pub async fn request_bound_check(&mut self) -> Result<(), ControlError> {
        self.send_frame(messages::check_bound(&self.config)?).await
    }

    pub async fn set_device_online(&mut self, online: bool) -> Result<(), ControlError> {
        self.device_online = online;
        self.send_device_list().await
    }

    pub async fn send_echo(&mut self) -> Result<(), ControlError> {
        self.send_frame(messages::echo(&self.config)?).await
    }

    pub async fn send_acc_reply(
        &mut self,
        snapshot: &AccSnapshot,
        result: u32,
    ) -> Result<(), ControlError> {
        self.send_frame(Frame {
            message_type: MessageType::AccReply as u32,
            body: snapshot.reply_body(result).into(),
        })
        .await?;
        tracing::debug!(result, "Sent AccReply");
        Ok(())
    }

    pub fn current_acc(&self) -> Option<&AccSnapshot> {
        self.current_acc.as_deref()
    }

    pub fn bound_user(&self) -> Option<&crate::acc::BoundUserSnapshot> {
        self.current_bound_user.as_deref()
    }

    pub fn is_bound(&self) -> Option<bool> {
        self.bound
    }

    pub async fn next_frame(&mut self) -> Result<Frame, ControlError> {
        if let Some(frame) = self.pending.pop_front() {
            return Ok(frame);
        }
        loop {
            let mut buffer = [0u8; 8192];
            let size = self.stream.read(&mut buffer).await?;
            if size == 0 {
                return Err(ControlError::Closed);
            }
            let frames = self.codec.feed(&buffer[..size])?;
            self.pending.extend(frames);
            if let Some(frame) = self.pending.pop_front() {
                return Ok(frame);
            }
        }
    }

    async fn wait_for(&mut self, expected: MessageType) -> Result<Frame, ControlError> {
        loop {
            let frame = self.next_frame().await?;
            if frame.message_type == expected as u32 {
                if expected == MessageType::CheckBoundReply {
                    let bound = self.update_bound(&frame)?;
                    tracing::debug!(
                        bound,
                        body_len = frame.body.len(),
                        "Received CheckBoundReply"
                    );
                } else {
                    tracing::debug!(
                        message_type = frame.message_type,
                        message = ?expected,
                        body_len = frame.body.len(),
                        "received control message"
                    );
                }
                return Ok(frame);
            }
            let message_type = frame.message_type;
            self.process_frame(frame).await?;
            tracing::debug!(
                message_type,
                expected = expected as u32,
                "Ignored asynchronous control message"
            );
        }
    }

    async fn send_frame(&mut self, frame: Frame) -> Result<(), ControlError> {
        tracing::debug!(
            message_type = frame.message_type,
            message = ?MessageType::from_wire(frame.message_type),
            body_len = frame.body.len(),
            "sent control message"
        );
        let encoded = frame.encode(DEFAULT_MAX_FRAME)?;
        self.stream.write_all(&encoded).await?;
        Ok(())
    }
}
