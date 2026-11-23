mod backend;
mod bridge;
mod error;
mod http;
mod sniff;
mod socks5;
mod types;

pub use backend::{Backend, DirectBackend};
pub use error::ProxyError;
pub use sniff::{inspect_client_stream, PrefixedStream};
pub use types::{AsyncReadWrite, BoxStream, BoxUdpSession, Endpoint, Mode, UdpSession};

use std::sync::Arc;

use tokio::net::TcpListener;
use tokio::sync::{oneshot, watch};
use tokio::task::JoinSet;

pub async fn serve(
    listener: TcpListener,
    backend: Arc<dyn Backend>,
    mode: Mode,
    max_channels: usize,
    mut shutdown: oneshot::Receiver<()>,
) -> Result<(), ProxyError> {
    let limit = Arc::new(tokio::sync::Semaphore::new(max_channels));
    let (handler_shutdown, handler_shutdown_rx) = watch::channel(false);
    let mut handlers = JoinSet::new();
    let result = loop {
        let (client, _) = tokio::select! {
            _ = &mut shutdown => break Ok(()),
            accepted = listener.accept() => match accepted {
                Ok(value) => value,
                Err(error) => break Err(error.into()),
            },
            result = handlers.join_next(), if !handlers.is_empty() => {
                if let Some(Err(error)) = result {
                    tracing::debug!(%error, "Proxy connection task failed");
                }
                continue;
            }
        };
        let permit = tokio::select! {
            _ = &mut shutdown => break Ok(()),
            permit = limit.clone().acquire_owned() => match permit {
                Ok(permit) => permit,
                Err(_) => break Err(ProxyError::InvalidRequest("proxy channel limit is closed".to_string())),
            },
        };
        let backend = backend.clone();
        let mut handler_shutdown = handler_shutdown_rx.clone();
        handlers.spawn(async move {
            let _permit = permit;
            let connection = async move {
                match mode {
                    Mode::Http => http::handle(client, backend).await,
                    Mode::Socks5 => socks5::handle(client, backend).await,
                    Mode::Mixed => handle_mixed(client, backend).await,
                }
            };
            let result = tokio::select! {
                _ = handler_shutdown.changed() => return,
                result = connection => result,
            };
            if let Err(error) = result {
                tracing::debug!(error = %error, "Proxy client failed");
            }
        });
    };

    drop(handler_shutdown);
    while let Some(result) = handlers.join_next().await {
        if let Err(error) = result {
            tracing::debug!(%error, "Proxy connection task failed during shutdown");
        }
    }
    result
}

async fn handle_mixed(
    client: tokio::net::TcpStream,
    backend: Arc<dyn Backend>,
) -> Result<(), ProxyError> {
    let mut first_byte = [0u8; 1];
    let size = client.peek(&mut first_byte).await?;
    if size == 0 {
        return Err(ProxyError::InvalidRequest(
            "empty proxy request".to_string(),
        ));
    }
    if first_byte[0] == 0x05 {
        socks5::handle(client, backend).await
    } else {
        http::handle(client, backend).await
    }
}
