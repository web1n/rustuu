use tokio::io::{AsyncReadExt, AsyncWriteExt};
use uu_proto::tproxy_frame::TproxyHeaderFrame;

use crate::error::ChannelError;

use super::{auth, TproxyTcpBridgeReader, TproxyTcpBridgeWriter};

impl TproxyTcpBridgeReader {
    /// Read raw post-authentication TProxyHeaders, preserving the header/body
    /// boundary used by the router's `TproxyBridge::process_packet` path.
    pub async fn recv_tproxy_headers(
        &mut self,
        buffer: &mut [u8],
    ) -> Result<Vec<TproxyHeaderFrame>, ChannelError> {
        if !self.pending_wire.is_empty() {
            let pending = std::mem::take(&mut self.pending_wire);
            let frames = self
                .header_codec
                .feed(&pending)
                .map_err(ChannelError::TproxyHeaderFrame)?;
            if !frames.is_empty() {
                return Ok(frames);
            }
        }
        let read = self
            .stream
            .read(buffer)
            .await
            .map_err(ChannelError::Connect)?;
        if read == 0 {
            return Err(ChannelError::TproxyClosed);
        }
        self.header_codec
            .feed(&buffer[..read])
            .map_err(ChannelError::TproxyHeaderFrame)
    }
}

impl TproxyTcpBridgeWriter {
    /// Send one complete raw TProxyHeader. This is required for the router's
    /// TPROXY UDP fallback because the `0x11` UDP frame is already the outer
    /// post-auth header.
    pub async fn send_tproxy_header(&mut self, frame: &[u8]) -> Result<(), ChannelError> {
        self.stream
            .write_all(&auth::encode_tproxy_header(self.xor_key, frame)?)
            .await
            .map_err(ChannelError::Connect)
    }
}
