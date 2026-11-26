use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum AcceleratorEvent {
    StatusChanged,
    Reconnecting,
    Disconnected,
    Failed(String),
    TunFailed(String),
    ProxyFailed(String),
}
