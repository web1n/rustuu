use async_trait::async_trait;
use tokio::time::Duration;

use crate::error::ProxyError;
use crate::types::{BoxStream, BoxUdpSession, Endpoint, UdpSession};

#[async_trait]
pub trait Backend: Send + Sync {
    async fn open(&self, target: Endpoint) -> Result<BoxStream, ProxyError>;

    /// Resolves a DNS message locally when possible, then delegates routing
    /// decisions to the active backend. `None` forwards it to its original
    /// DNS destination.
    async fn resolve_dns(&self, query: &[u8]) -> Result<Option<Vec<u8>>, ProxyError> {
        if let Some(response) = uu_net::host_dns_response(query) {
            return Ok(Some(response));
        }
        self.resolve_dns_query(query).await
    }

    /// Resolves a DNS wire query through a trusted resolver when the query
    /// matches the active routing policy. `None` forwards it to its original
    /// DNS destination.
    async fn resolve_dns_query(&self, _query: &[u8]) -> Result<Option<Vec<u8>>, ProxyError> {
        Ok(None)
    }

    async fn open_udp(&self) -> Result<BoxUdpSession, ProxyError> {
        Err(ProxyError::Unsupported(
            "UDP backend is not implemented".to_string(),
        ))
    }

    async fn open_with_sni(
        &self,
        target: Endpoint,
        _sni: Option<&str>,
    ) -> Result<BoxStream, ProxyError> {
        self.open(target).await
    }

    fn supports_udp(&self) -> bool {
        false
    }
}

pub struct DirectBackend;

#[async_trait]
impl Backend for DirectBackend {
    async fn open(&self, target: Endpoint) -> Result<BoxStream, ProxyError> {
        let stream = uu_net::connect_tcp(&target.host, target.port, Duration::from_secs(3)).await?;
        Ok(Box::new(stream))
    }

}
