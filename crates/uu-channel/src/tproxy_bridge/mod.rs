//! TCP transport for the UU TPROXY bridge.
//!
//! This module implements the confirmed application protocol only. It does
//! not create a transparent socket, install routes, or infer an endpoint from
//! the ordinary `RawConfig::data_port`. Those jobs belong to a platform/runtime
//! adapter once the server-side endpoint mapping is known.

mod auth;
mod io;

#[cfg(test)]
mod tests;

use std::net::Ipv4Addr;
use std::time::Duration;

use tokio::io::AsyncWriteExt;
use tokio::net::{tcp::OwnedReadHalf, tcp::OwnedWriteHalf, TcpStream};
use tokio::time::timeout;
use uu_crypto::tproxy;
use uu_proto::tproxy_auth::{
    decode_auth_response_with_key, TproxyAuthResponse, TproxyLogin, TproxyLoginPacketType,
};

use crate::error::ChannelError;

pub(super) const READ_BUFFER_SIZE: usize = 16 * 1024;

pub struct TproxyTcpBridge {
    stream: TcpStream,
    pending_wire: Vec<u8>,
    xor_key: u8,
    auth: TproxyAuthResponse,
}

pub struct TproxyTcpBridgeReader {
    pub(super) stream: OwnedReadHalf,
    pub(super) header_codec: uu_proto::tproxy_frame::TproxyHeaderFrameCodec,
    pub(super) pending_wire: Vec<u8>,
}

pub struct TproxyTcpBridgeWriter {
    pub(super) stream: OwnedWriteHalf,
    pub(super) xor_key: u8,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TproxyLoginEncryption {
    Plain,
    AesGcm,
}

pub struct TproxyConnectOptions<'a> {
    pub host: &'a str,
    pub port: u16,
    pub key_peer: Ipv4Addr,
    pub key_peer_port: u16,
    pub login: &'a TproxyLogin,
    pub packet_type: TproxyLoginPacketType,
    pub login_encryption: TproxyLoginEncryption,
    pub connect_timeout: Duration,
}

impl TproxyTcpBridge {
    /// Connect and perform the confirmed encrypted login exchange.
    pub async fn connect(
        host: &str,
        port: u16,
        key_peer: Ipv4Addr,
        key_peer_port: u16,
        login: &TproxyLogin,
        packet_type: TproxyLoginPacketType,
        connect_timeout: Duration,
    ) -> Result<Self, ChannelError> {
        Self::connect_with_login_encryption(TproxyConnectOptions {
            host,
            port,
            key_peer,
            key_peer_port,
            login,
            packet_type,
            login_encryption: TproxyLoginEncryption::AesGcm,
            connect_timeout,
        })
        .await
    }

    /// Variant for servers that advertise or require a plaintext login body.
    /// The response may still use method 2; its method is decoded separately.
    pub async fn connect_with_login_encryption(
        options: TproxyConnectOptions<'_>,
    ) -> Result<Self, ChannelError> {
        let TproxyConnectOptions {
            host,
            port,
            key_peer,
            key_peer_port,
            login,
            packet_type,
            login_encryption,
            connect_timeout,
        } = options;
        let mut stream = uu_net::connect_tcp(host, port, connect_timeout)
            .await
            .map_err(ChannelError::Connect)?;
        let key = tproxy::derive_key(key_peer, key_peer_port);
        let login_frame = match login_encryption {
            TproxyLoginEncryption::Plain => login
                .encode_frame(packet_type)
                .map_err(ChannelError::TproxyAuth)?,
            TproxyLoginEncryption::AesGcm => login
                .encode_encrypted_frame(packet_type, &key)
                .map_err(ChannelError::TproxyAuth)?,
        };

        timeout(connect_timeout, stream.write_all(&login_frame))
            .await
            .map_err(|_| ChannelError::TproxyTimeout("login write"))?
            .map_err(ChannelError::Connect)?;

        let (response, pending_wire) = auth::read_auth_frame(&mut stream, connect_timeout).await?;
        let encoded_response = response.encode().map_err(ChannelError::TproxyFrame)?;
        let auth = decode_auth_response_with_key(&encoded_response, Some(&key))
            .map_err(ChannelError::TproxyAuth)?;
        if auth.result != 0 {
            return Err(ChannelError::TproxyRejected(auth.result));
        }

        let xor_key = auth.checked_xor_key().map_err(ChannelError::TproxyAuth)?;
        Ok(Self {
            stream,
            pending_wire,
            xor_key,
            auth,
        })
    }

    pub fn auth(&self) -> &TproxyAuthResponse {
        &self.auth
    }

    /// Split the authenticated bridge so one task can read while another
    /// writes. Any bytes read together with the auth response stay queued for
    /// the raw post-auth header codec.
    pub fn into_split(self) -> (TproxyTcpBridgeReader, TproxyTcpBridgeWriter) {
        let (reader, writer) = self.stream.into_split();
        (
            TproxyTcpBridgeReader {
                stream: reader,
                header_codec: uu_proto::tproxy_frame::TproxyHeaderFrameCodec::new(
                    (self.xor_key != 0).then_some(self.xor_key),
                ),
                pending_wire: self.pending_wire,
            },
            TproxyTcpBridgeWriter {
                stream: writer,
                xor_key: self.xor_key,
            },
        )
    }
}
