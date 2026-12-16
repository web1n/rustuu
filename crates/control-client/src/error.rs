use serde_json::Value;
use thiserror::Error;
use uu_account::AccountError;

#[derive(Debug, Error)]
pub enum ControlClientError {
    #[error(transparent)]
    Account(#[from] AccountError),

    #[error("Invalid control request: {0}")]
    Validation(String),

    #[error("Operation {operation} failed: {message}")]
    ServerFailed {
        operation: String,
        message: String,
        response: Value,
    },

    #[error("device with MAC {mac} was not found; available devices: {available}")]
    DeviceNotFound { mac: String, available: String },
}

impl ControlClientError {
    pub fn is_session_expired(&self) -> bool {
        matches!(
            self,
            Self::Account(uu_account::AccountError::SessionExpired)
        )
    }

    pub(crate) fn server_failed(operation: &str, response: Value) -> Self {
        let status = response
            .get("status")
            .and_then(Value::as_str)
            .unwrap_or("unknown");
        let message = ["message", "msg", "error"]
            .iter()
            .find_map(|key| response.get(*key).and_then(Value::as_str))
            .map(str::to_string)
            .unwrap_or_else(|| format!("server returned status={status}"));
        Self::ServerFailed {
            operation: operation.to_string(),
            message,
            response,
        }
    }

    pub(crate) fn from_setting_error(error: AccountError) -> Self {
        match error {
            AccountError::ApiFailure {
                action,
                status,
                message,
                response,
            } if action == "acc mode setting" => Self::ServerFailed {
                operation: "router_acc_mode_setting".to_string(),
                message: message.map_or_else(
                    || format!("{action} failed with status {status}"),
                    |message| format!("{action} failed with status {status}: {message}"),
                ),
                response,
            },
            error => Self::Account(error),
        }
    }
}
