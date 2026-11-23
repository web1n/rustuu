use async_trait::async_trait;
use tokio::io::{AsyncRead, AsyncWrite};

use crate::error::ProxyError;

pub type BoxStream = Box<dyn AsyncReadWrite + Send + Unpin>;

pub type BoxUdpSession = Box<dyn UdpSession + Send + Sync>;

pub trait AsyncReadWrite: AsyncRead + AsyncWrite {}
impl<T: AsyncRead + AsyncWrite + ?Sized> AsyncReadWrite for T {}

#[async_trait]
pub trait UdpSession: Send + Sync {
    async fn send_to(
        &self,
        payload: &[u8],
        source_port: u16,
        target: &Endpoint,
    ) -> Result<(), ProxyError>;

    async fn recv_from(&self, payload: &mut [u8]) -> Result<(usize, Endpoint), ProxyError>;
}

#[async_trait]
impl<T> UdpSession for Box<T>
where
    T: UdpSession + ?Sized,
{
    async fn send_to(
        &self,
        payload: &[u8],
        source_port: u16,
        target: &Endpoint,
    ) -> Result<(), ProxyError> {
        (**self).send_to(payload, source_port, target).await
    }

    async fn recv_from(&self, payload: &mut [u8]) -> Result<(usize, Endpoint), ProxyError> {
        (**self).recv_from(payload).await
    }
}

#[derive(Debug, Clone, Copy)]
pub enum Mode {
    Http,
    Socks5,
    Mixed,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Endpoint {
    pub host: String,
    pub port: u16,
}
