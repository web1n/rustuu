pub mod api;

use rustuu_common::AccelerationPhase;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct EngineOptions {
    pub auto_system_proxy: bool,
    pub auto_tun: bool,
}

impl Default for EngineOptions {
    fn default() -> Self {
        Self {
            auto_system_proxy: true,
            auto_tun: true,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum EngineEvent {
    StatusChanged,
    Reconnecting,
    Disconnected,
    Failed(String),
    TunFailed(String),
    ProxyFailed(String),
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct EngineSnapshot {
    pub connected: bool,
    pub bound: Option<bool>,
    pub connected_nodes: usize,
    pub phase: AccelerationPhase,
    pub game: Option<String>,
    pub zone: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EngineStatus {
    pub snapshot: EngineSnapshot,
    pub reconnecting: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EngineUpdate {
    pub event: EngineEvent,
    pub status: EngineStatus,
}

#[derive(Debug, serde::Serialize, serde::Deserialize, thiserror::Error)]
pub enum EngineError {
    #[error("{0}")]
    Message(String),
    #[error(transparent)]
    Call(#[from] remoc::rtc::CallError),
}
