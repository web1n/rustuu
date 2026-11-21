use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize)]
pub struct RouterInfo {
    pub mac: String,
    pub model: String,
    pub r#type: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct AccelerationStatus {
    pub phase: AccelerationPhase,
    pub game: Option<String>,
    pub zone: Option<String>,
}

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[repr(u8)]
#[serde(rename_all = "snake_case")]
pub enum AccelerationPhase {
    #[default]
    Idle = 0,
    Starting = 1,
    Active = 2,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ProxyInfo {
    pub host: String,
    pub port: u16,
}

#[derive(Debug, Clone, Serialize)]
pub struct AppStatus {
    pub connection: ConnectionState,
    pub account_service: AccountServiceState,
    pub is_bound: bool,
    pub control_bound: bool,
    pub acceleration: AccelerationStatus,
    pub router: RouterInfo,
    pub account: Option<String>,
    pub avatar: Option<String>,
    pub message: Option<String>,
}

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum AccountServiceState {
    Unknown,
    Available,
    Unavailable,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ConnectionState {
    Connected,
    Reconnecting,
    Disconnected,
}

#[cfg(test)]
mod tests {
    use super::{AccelerationPhase, AccelerationStatus, AccountServiceState, ConnectionState};
    use serde_json::json;

    #[test]
    fn acceleration_status_serializes_phase() {
        let value = serde_json::to_value(AccelerationStatus {
            phase: AccelerationPhase::Starting,
            game: Some("Steam".to_string()),
            zone: Some("Japan".to_string()),
        })
        .unwrap();
        assert_eq!(
            value,
            json!({"phase": "starting", "game": "Steam", "zone": "Japan"})
        );
    }

    #[test]
    fn connection_state_serializes_for_ui_consumers() {
        let value = serde_json::to_value(ConnectionState::Reconnecting).unwrap();
        assert_eq!(value, serde_json::Value::String("reconnecting".to_string()));
    }

    #[test]
    fn account_service_state_serializes_for_ui_consumers() {
        let value = serde_json::to_value(AccountServiceState::Unavailable).unwrap();
        assert_eq!(value, serde_json::Value::String("unavailable".to_string()));
    }
}
