use serde_json::Value;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum AccountError {
    #[error("account session expired")]
    SessionExpired,
    #[error("certificate base64 failed: {0}")]
    Certificate(#[from] base64::DecodeError),
    #[error("JSON failed: {0}")]
    Json(#[from] serde_json::Error),
    #[error("HTTP request failed: {0}")]
    Http(#[from] reqwest::Error),
    #[error("network setup failed: {0}")]
    Network(#[from] std::io::Error),
    #[error("API response is invalid: {0}")]
    Response(String),
    #[error("API operation {action} failed with status {status}")]
    ApiFailure {
        action: String,
        status: String,
        response: Value,
    },
    #[error("AES operation failed")]
    Crypto,
}
