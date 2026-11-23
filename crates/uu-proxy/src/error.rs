use thiserror::Error;

#[derive(Debug, Error)]
pub enum ProxyError {
    #[error("invalid request: {0}")]
    InvalidRequest(String),
    #[error("target is not allowed")]
    TargetNotAllowed,
    #[error("unsupported: {0}")]
    Unsupported(String),
    #[error("upstream failed: {0}")]
    Upstream(#[source] Box<dyn std::error::Error + Send + Sync>),
    #[error("proxy protocol failed: {0}")]
    Protocol(#[source] Box<dyn std::error::Error + Send + Sync>),
    #[error("I/O failed: {0}")]
    Io(#[from] std::io::Error),
}
