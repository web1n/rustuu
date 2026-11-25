use thiserror::Error;

#[derive(Debug, Error)]
pub enum RuntimeError {
    #[error("control session failed: {0}")]
    Control(#[from] uu_control::ControlError),
    #[error("mainlink session failed: {0}")]
    Mainlink(#[from] uu_mainlink::MainlinkError),
    #[error("live session failed: {0}")]
    Session(String),
}
