use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GameCatalog {
    pub games: Vec<GameOption>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GameOption {
    pub id: String,
    pub name: String,
    pub icon_url: Option<String>,
    pub large_icon_url: Option<String>,
    pub support_fence_mode: u64,
    pub zones: Vec<ZoneOption>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ServerOption {
    pub id: String,
    pub name: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ZoneOption {
    pub id: String,
    pub name: String,
    pub server_id: Option<String>,
    pub server_name: Option<String>,
    pub servers: Vec<ServerOption>,
    pub server_auto: bool,
    pub zone_auto: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SavedSelection {
    pub game_id: Option<String>,
    pub game_name: Option<String>,
    pub zone_id: Option<String>,
    pub zone_name: Option<String>,
    pub server_id: Option<String>,
    pub icon_url: Option<String>,
}

impl SavedSelection {
    pub fn from_value(value: &Value) -> Option<Self> {
        if value.get("acc_mode").and_then(Value::as_str) != Some("game") {
            return None;
        }
        Some(Self {
            game_id: value
                .get("game_id")
                .and_then(Value::as_str)
                .map(str::to_string),
            game_name: value
                .get("game_name")
                .and_then(Value::as_str)
                .map(str::to_string),
            zone_id: value
                .get("zone_id")
                .and_then(Value::as_str)
                .map(str::to_string),
            zone_name: value
                .get("zone_name")
                .and_then(Value::as_str)
                .map(str::to_string),
            server_id: value
                .get("server_id")
                .and_then(Value::as_str)
                .map(str::to_string),
            icon_url: value
                .get("icon_url")
                .and_then(Value::as_str)
                .map(str::to_string),
        })
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::SavedSelection;

    #[test]
    fn saved_selection_only_accepts_game_mode_and_keeps_optional_fields() {
        let selection = SavedSelection::from_value(&json!({
            "acc_mode": "game",
            "game_id": "game-1",
            "zone_id": "zone-2",
            "server_id": "server-3"
        }))
        .unwrap();
        assert_eq!(selection.game_id.as_deref(), Some("game-1"));
        assert_eq!(selection.zone_id.as_deref(), Some("zone-2"));
        assert_eq!(selection.server_id.as_deref(), Some("server-3"));
        assert_eq!(selection.game_name, None);
        assert!(SavedSelection::from_value(&json!({"acc_mode": "speed"})).is_none());
        assert!(SavedSelection::from_value(&json!({})).is_none());
    }
}
