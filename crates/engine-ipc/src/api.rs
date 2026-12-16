use crate::{EngineError, EngineOptions, EngineStatus, EngineUpdate};
use remoc::rch;
use rustuu_logging::LogRecord;
use uu_control::ControlConfig;

#[remoc::rtc::remote(server(Shared), tracing(level = "debug"))]
pub trait EngineApi {
    async fn subscribe(&self) -> Result<rch::broadcast::Receiver<EngineUpdate>, EngineError>;

    async fn subscribe_logs(
        &self,
    ) -> Result<(Vec<LogRecord>, rch::broadcast::Receiver<LogRecord>), EngineError>;

    async fn initialize(
        &self,
        config: Option<ControlConfig>,
        options: EngineOptions,
        mixed_proxy_port: u16,
    ) -> Result<EngineStatus, EngineError>;

    #[tracing(level = "trace")]
    async fn snapshot(&self) -> Result<EngineStatus, EngineError>;

    async fn request_bound_check(&self) -> Result<(), EngineError>;

    async fn reconnect(&self) -> Result<(), EngineError>;
}
