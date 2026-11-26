use std::{io, net::SocketAddr, sync::Arc};

use arc_swap::ArcSwap;
use async_trait::async_trait;
use tokio::net::TcpListener;
use uu_proxy::{Backend, BoxStream, BoxUdpSession, Endpoint, ProxyError};

pub(crate) async fn bind_listener(port: u16) -> io::Result<(TcpListener, SocketAddr)> {
    let listener = TcpListener::bind(("127.0.0.1", port)).await?;
    let address = listener.local_addr()?;
    Ok((listener, address))
}

pub(crate) struct BackendSlot {
    backend: ArcSwap<BackendSnapshot>,
}

struct BackendSnapshot(Arc<dyn Backend>);

impl BackendSlot {
    pub(crate) fn new() -> Arc<Self> {
        Arc::new(Self {
            backend: ArcSwap::from_pointee(BackendSnapshot(Arc::new(uu_proxy::DirectBackend))),
        })
    }

    pub(crate) fn replace(&self, backend: Arc<dyn Backend>) {
        self.backend.store(Arc::new(BackendSnapshot(backend)));
    }

    fn current(&self) -> Arc<BackendSnapshot> {
        self.backend.load_full()
    }
}

#[async_trait]
impl Backend for BackendSlot {
    async fn open(&self, target: Endpoint) -> Result<BoxStream, ProxyError> {
        let backend = self.current();
        backend.0.open(target).await
    }

    async fn resolve_dns_query(&self, query: &[u8]) -> Result<Option<Vec<u8>>, ProxyError> {
        let backend = self.current();
        backend.0.resolve_dns_query(query).await
    }

    async fn open_with_sni(
        &self,
        target: Endpoint,
        sni: Option<&str>,
    ) -> Result<BoxStream, ProxyError> {
        let backend = self.current();
        backend.0.open_with_sni(target, sni).await
    }

    fn supports_udp(&self) -> bool {
        true
    }

    async fn open_udp(&self) -> Result<BoxUdpSession, ProxyError> {
        let backend = self.current();
        backend.0.open_udp().await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct NamedBackend(&'static str);

    #[async_trait]
    impl Backend for NamedBackend {
        async fn open(&self, _target: Endpoint) -> Result<BoxStream, ProxyError> {
            Err(ProxyError::InvalidRequest(self.0.into()))
        }
    }

    #[tokio::test]
    async fn new_connections_use_the_replaced_backend() {
        let slot = BackendSlot::new();
        let target = Endpoint {
            host: "example.test".into(),
            port: 443,
        };

        slot.replace(Arc::new(NamedBackend("first backend")));
        let first = match slot.open(target.clone()).await {
            Ok(_) => panic!("first backend should reject the connection"),
            Err(error) => error,
        };
        assert!(matches!(first, ProxyError::InvalidRequest(message) if message == "first backend"));

        slot.replace(Arc::new(NamedBackend("replacement backend")));
        let replaced = match slot.open(target).await {
            Ok(_) => panic!("replacement backend should reject the connection"),
            Err(error) => error,
        };
        assert!(
            matches!(replaced, ProxyError::InvalidRequest(message) if message == "replacement backend")
        );
    }
}
