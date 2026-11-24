use std::collections::HashSet;

use serde_json::{Map, Value};

use crate::error::AccountError;

use super::models::{GameCatalog, GameOption, ServerOption, ZoneOption};

impl GameCatalog {
    pub fn from_response(value: &Value) -> Result<Self, AccountError> {
        let games_value = value
            .get("gamelist")
            .and_then(|value| value.get("pc"))
            .ok_or_else(|| AccountError::Response("game list has no pc catalog".to_string()))?;
        let zones = value
            .get("zonelist")
            .and_then(Value::as_object)
            .ok_or_else(|| AccountError::Response("game list has no zone catalog".to_string()))?;
        let servers = value
            .get("serverlist")
            .and_then(Value::as_object)
            .ok_or_else(|| AccountError::Response("game list has no server catalog".to_string()))?;

        let mut games = Vec::new();
        let mut seen_game_ids = HashSet::new();
        collect_games(games_value, zones, servers, &mut seen_game_ids, &mut games);
        games.sort_by(|left, right| left.name.cmp(&right.name));
        Ok(Self { games })
    }

    pub fn find_game(&self, id: &str) -> Option<&GameOption> {
        self.games.iter().find(|game| game.id == id)
    }
}

fn collect_games<'a>(
    value: &'a Value,
    zones: &Map<String, Value>,
    servers: &Map<String, Value>,
    seen_game_ids: &mut HashSet<&'a str>,
    games: &mut Vec<GameOption>,
) {
    match value {
        Value::Array(values) => {
            for value in values {
                collect_games(value, zones, servers, seen_game_ids, games);
            }
        }
        Value::Object(object) => {
            if let (Some(id), Some(name)) = (
                object.get("game_id").and_then(Value::as_str),
                object.get("game_name").and_then(Value::as_str),
            ) {
                if !seen_game_ids.insert(id) {
                    return;
                }
                games.push(parse_game(object, id, name, zones, servers));
                return;
            }
            for value in object.values() {
                collect_games(value, zones, servers, seen_game_ids, games);
            }
        }
        _ => {}
    }
}

fn parse_game(
    object: &Map<String, Value>,
    id: &str,
    name: &str,
    zones: &Map<String, Value>,
    servers: &Map<String, Value>,
) -> GameOption {
    GameOption {
        id: id.to_string(),
        name: name.to_string(),
        icon_url: object
            .get("icon_url")
            .and_then(Value::as_str)
            .map(str::to_string),
        large_icon_url: object
            .get("large_icon_url")
            .and_then(Value::as_str)
            .map(str::to_string),
        support_fence_mode: object
            .get("support_fence_mode")
            .and_then(Value::as_u64)
            .unwrap_or_default(),
        zones: zones
            .get(id)
            .map(|value| parse_zones(value, servers))
            .unwrap_or_default(),
    }
}

fn parse_zones(value: &Value, servers: &Map<String, Value>) -> Vec<ZoneOption> {
    let Some(values) = value.as_array() else {
        return Vec::new();
    };
    values
        .iter()
        .filter_map(|value| {
            let id = value.get("zone_id")?.as_str()?.to_string();
            let name = value.get("zone_name")?.as_str()?.to_string();
            let server_options = parse_servers(servers.get(&id));
            let server = server_options.first();
            let zone_auto = name == "智能匹配";
            let server_auto = zone_auto || server_options.len() <= 1;
            Some(ZoneOption {
                id,
                name,
                server_id: server.map(|value| value.id.clone()),
                server_name: server.map(|value| value.name.clone()),
                servers: server_options,
                server_auto,
                zone_auto,
            })
        })
        .collect()
}

fn parse_servers(value: Option<&Value>) -> Vec<ServerOption> {
    let Some(values) = value.and_then(Value::as_array) else {
        return Vec::new();
    };
    values
        .iter()
        .filter_map(|value| {
            Some(ServerOption {
                id: value.get("server_id")?.as_str()?.to_string(),
                name: value.get("server_name")?.as_str()?.to_string(),
            })
        })
        .collect()
}
