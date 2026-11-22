//! The dual-channel raw TCP data path.
//!
//! A successful 101xx mainlink login establishes the session and XOR key.
//! The paired 100xx connection then receives command 8 with
//! `need_responce=0` and transitions directly to the XOR-protected byte
//! stream. It must not wait for the command-9 frame used by the legacy path.

use std::net::IpAddr;

use crate::config::RawConfig;
use crate::error::ChannelError;
use crate::raw_open::open_raw_transport;
use crate::stream::XorStream;

pub(crate) struct DualRawTcpChannel {
    stream: XorStream,
}

impl DualRawTcpChannel {
    pub(crate) async fn open_ip(
        config: &RawConfig,
        target_ip: IpAddr,
        target_port: u16,
    ) -> Result<Self, ChannelError> {
        let stream = open_raw_transport(config, target_ip, target_port, 0, "dual-raw").await?;

        Ok(Self {
            stream: XorStream::new(stream, config.xor_key),
        })
    }

    pub(crate) fn into_stream(self) -> XorStream {
        self.stream
    }
}

#[cfg(test)]
mod tests {
    use super::DualRawTcpChannel;
    use crate::{RawConfig, TcpChannelMode};
    use std::net::{IpAddr, Ipv4Addr};
    use std::time::Duration;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;
    use uu_proto::frame::DEFAULT_MAX_FRAME;
    use uu_proto::proxy_packet;

    fn config(port: u16) -> RawConfig {
        RawConfig {
            data_host: "127.0.0.1".to_owned(),
            data_port: port,
            tcp_channel_mode: TcpChannelMode::DualRaw,
            update_sni_port: None,
            session_id: 7,
            xor_key: 0x3e,
            connect_timeout: Duration::from_secs(1),
            udp_over_tcp: None,
            udp_header_extend_size: None,
            udp_use_new_proto: None,
        }
    }

    #[tokio::test]
    async fn sends_need_response_zero_and_enters_raw_stream() {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.unwrap();
            let mut length = [0u8; 4];
            stream.read_exact(&mut length).await.unwrap();
            let length = u32::from_be_bytes(length) as usize;
            assert!(length <= DEFAULT_MAX_FRAME);
            let mut request = vec![0u8; length];
            stream.read_exact(&mut request).await.unwrap();
            let packet = proxy_packet::decode(&request).unwrap();
            assert_eq!(packet.command, Some(8));
            let json: serde_json::Value =
                serde_json::from_slice(&packet.encrypted.unwrap()).unwrap();
            assert_eq!(json["session_id"], 7);
            assert_eq!(json["dst_ip"], "198.51.100.9");
            assert_eq!(json["dst_port"], 443);
            assert_eq!(json["need_responce"], 0);

            let mut wire = b"hello".to_vec();
            uu_crypto::xor::apply(&mut wire, 0x3e);
            stream.write_all(&wire).await.unwrap();
            let mut echoed = [0u8; 5];
            stream.read_exact(&mut echoed).await.unwrap();
            assert_eq!(&echoed, &[0x56, 0x5b, 0x52, 0x52, 0x51]);
        });

        let channel = DualRawTcpChannel::open_ip(
            &config(port),
            IpAddr::V4(Ipv4Addr::new(198, 51, 100, 9)),
            443,
        )
        .await
        .unwrap();
        let mut stream = channel.into_stream();
        let mut received = [0u8; 5];
        stream.read_exact(&mut received).await.unwrap();
        assert_eq!(&received, b"hello");
        stream.write_all(b"hello").await.unwrap();
        server.await.unwrap();
    }
}
