use serde_json::Value;
use thiserror::Error;

use std::error::Error as StdError;

#[derive(Debug, Error)]
pub enum AccountError {
    #[error("account session expired")]
    SessionExpired,
    #[error("certificate base64 failed: {0}")]
    Certificate(#[from] base64::DecodeError),
    #[error("JSON failed: {0}")]
    Json(#[from] serde_json::Error),
    #[error("HTTP request failed: {details}")]
    Http {
        #[source]
        source: reqwest::Error,
        details: String,
    },
    #[error("network setup failed: {0}")]
    Network(#[from] std::io::Error),
    #[error("API response is invalid: {0}")]
    Response(String),
    #[error(
        "API operation {action} failed with status {status}{message_suffix}",
        message_suffix = message
            .as_deref()
            .map(|message| format!(": {message}"))
            .unwrap_or_default()
    )]
    ApiFailure {
        action: String,
        status: String,
        message: Option<String>,
        response: Value,
    },
    #[error("AES operation failed")]
    Crypto,
}

impl From<reqwest::Error> for AccountError {
    fn from(source: reqwest::Error) -> Self {
        let details = error_causes(&source);
        Self::Http { source, details }
    }
}

pub(crate) fn error_causes(error: &(dyn StdError + 'static)) -> String {
    let mut causes = Vec::new();
    let mut cause = error.source();
    while let Some(error) = cause {
        causes.push(error.to_string());
        cause = error.source();
    }
    if causes.is_empty() {
        error.to_string()
    } else {
        causes.join(": ")
    }
}
