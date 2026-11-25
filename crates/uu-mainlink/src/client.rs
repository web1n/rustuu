use std::time::{SystemTime, UNIX_EPOCH};

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio_rustls::rustls::pki_types::ServerName;

use crate::client_transport::{pinned_tls_connector, random_prefix, tls_connector, MainlinkIo};
use crate::commands;
use crate::error::MainlinkError;
use crate::frame::{decode_response, encode_command, MainlinkCommand, MainlinkResponse, MAX_FRAME};
use crate::login::{encode_login, LoginCredentials, LoginOptions};
use uu_net::connect_tcp;
use uu_proto::frame::{FrameError, LengthPrefixedCodec};

#[derive(Debug, Clone, Copy)]
pub enum MainlinkTransport {
    Raw,
    Tls,
    TlsPinned,
}

pub struct MainlinkConfig {
    pub host: String,
    pub port: u16,
    pub login: LoginCredentials,
    pub options: LoginOptions,
    pub transport: MainlinkTransport,
    pub server_name: Option<String>,
    pub random_prefix: bool,
}

pub struct MainlinkClient {
    stream: Box<dyn MainlinkIo>,
    endpoint: String,
}

impl MainlinkClient {
    pub async fn connect(config: MainlinkConfig) -> Result<Self, MainlinkError> {
        let mut raw = connect_tcp(
            &config.host,
            config.port,
            tokio::time::Duration::from_secs(2),
        )
        .await?;
        if config.random_prefix {
            let prefix = random_prefix().await?;
            raw.write_all(&prefix).await?;
            tracing::debug!(length = prefix.len(), "Mainlink random prefix sent");
        }
        let mut stream: Box<dyn MainlinkIo> = match config.transport {
            MainlinkTransport::Raw => Box::new(raw),
            MainlinkTransport::Tls | MainlinkTransport::TlsPinned => {
                let server_name = config
                    .server_name
                    .clone()
                    .unwrap_or_else(|| config.host.clone());
                let server_name = ServerName::try_from(server_name)
                    .map_err(|_| MainlinkError::InvalidServerName)?;
                let connector = if matches!(config.transport, MainlinkTransport::TlsPinned) {
                    pinned_tls_connector()
                } else {
                    tls_connector()
                };
                let tls = connector
                    .connect(server_name, raw)
                    .await
                    .map_err(|error| MainlinkError::Tls(error.to_string()))?;
                Box::new(tls)
            }
        };
        tracing::debug!(
            host = %config.host,
            port = config.port,
            transport = ?config.transport,
            "Mainlink transport ready"
        );
        let endpoint = format!("{}:{}", config.host, config.port);
        let login = encode_login(&config.login, &config.options)?;
        let frame = encode_command(&endpoint, MainlinkCommand::Login.into(), &login, None)?;
        stream.write_all(&frame).await?;
        Ok(Self { stream, endpoint })
    }

    pub async fn send_command(
        &mut self,
        command: u32,
        payload: &[u8],
        field2: Option<u32>,
    ) -> Result<(), MainlinkError> {
        let frame = encode_command(&self.endpoint, command, payload, field2)?;
        self.stream.write_all(&frame).await?;
        Ok(())
    }

    pub async fn send_channel_open(
        &mut self,
        session_id: u64,
        dst_ip: &str,
        dst_port: u16,
        need_response: u8,
    ) -> Result<(), MainlinkError> {
        let payload = commands::channel_open(session_id, dst_ip, dst_port, need_response)?;
        self.send_command(MainlinkCommand::ChannelOpen.into(), &payload, None)
            .await
    }

    pub async fn send_channel_bind(
        &mut self,
        session_id: u64,
        channel_id: u32,
    ) -> Result<(), MainlinkError> {
        let payload = commands::channel_bind(session_id, channel_id)?;
        self.send_command(MainlinkCommand::ChannelBind.into(), &payload, None)
            .await
    }

    pub async fn send_keepalive(&mut self) -> Result<(), MainlinkError> {
        let timestamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();
        let payload = commands::keepalive(timestamp)?;
        self.send_command(MainlinkCommand::Keepalive.into(), &payload, None)
            .await
    }

    pub async fn next_response(&mut self) -> Result<MainlinkResponse, MainlinkError> {
        let mut length = [0u8; 4];
        if self.stream.read_exact(&mut length).await.is_err() {
            return Err(MainlinkError::Truncated);
        }
        let declared = LengthPrefixedCodec::body_length(&length, MAX_FRAME)
            .map_err(map_frame_error)?
            .ok_or(MainlinkError::Truncated)?;
        let mut body = vec![0u8; declared];
        self.stream.read_exact(&mut body).await?;
        decode_response(&self.endpoint, &body)
    }
}

fn map_frame_error(error: FrameError) -> MainlinkError {
    match error {
        FrameError::LengthOutOfRange(length) => MainlinkError::FrameTooLarge(length),
        FrameError::LengthOverflow => MainlinkError::Truncated,
    }
}
