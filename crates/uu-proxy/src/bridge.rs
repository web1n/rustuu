use tokio::io::AsyncWriteExt;
use tokio::io::{AsyncRead, AsyncWrite};

use crate::error::ProxyError;
use crate::types::BoxStream;

pub(crate) async fn bridge<C>(mut client: C, mut upstream: BoxStream) -> Result<(), ProxyError>
where
    C: AsyncRead + AsyncWrite + Unpin,
{
    tokio::io::copy_bidirectional(&mut client, &mut upstream).await?;
    let _ = client.shutdown().await;
    let _ = upstream.shutdown().await;
    Ok(())
}
