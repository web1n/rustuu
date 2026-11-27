use thiserror::Error;

use rustuu_control_client::ControlClientError;

#[derive(Debug, Error)]
pub enum AppError {
    #[error(transparent)]
    Control(#[from] ControlClientError),

    #[error("Invalid application request: {0}")]
    Validation(String),

    #[error("Application state is unavailable: {0}")]
    State(String),

    #[error("Router MAC is not configured")]
    RouterNotConfigured,

    #[error("Failed to save application settings: {0}")]
    Settings(String),

    #[error("Session operation failed: {0}")]
    Session(String),

    #[error("Account service is unavailable")]
    AccountServiceUnavailable,

    #[error("Account session is not valid")]
    AccountSessionInvalid,

    #[error("Acceleration service is not ready")]
    AccelerationServiceNotReady,
}

pub type AppResult<T> = Result<T, AppError>;
