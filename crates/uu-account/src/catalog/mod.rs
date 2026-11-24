mod models;
mod parse;

pub use models::{GameCatalog, GameOption, SavedSelection, ServerOption, ZoneOption};

#[cfg(test)]
mod tests {
    use super::GameCatalog;
    use serde_json::json;

    #[test]
    fn server_auto_depends_on_zone_server_count() {
        let catalog = GameCatalog::from_response(&json!({
            "gamelist": {
                "pc": [{"game_id": "game", "game_name": "Game"}]
            },
            "zonelist": {
                "game": [
                    {"zone_id": "smart", "zone_name": "智能匹配"},
                    {"zone_id": "single", "zone_name": "Single"},
                    {"zone_id": "multiple", "zone_name": "Multiple"}
                ]
            },
            "serverlist": {
                "smart": [{"server_id": "smart-server", "server_name": "Smart"}],
                "single": [{"server_id": "single-server", "server_name": "Single"}],
                "multiple": [
                    {"server_id": "server-a", "server_name": "A"},
                    {"server_id": "server-b", "server_name": "B"}
                ]
            }
        }))
        .expect("catalog should parse");

        let zones = &catalog.find_game("game").expect("game should exist").zones;
        assert!(zones[0].server_auto);
        assert!(zones[1].server_auto);
        assert!(!zones[2].server_auto);
        assert_eq!(zones[2].server_id.as_deref(), Some("server-a"));
        assert_eq!(zones[2].servers.len(), 2);
        assert_eq!(zones[2].servers[1].name, "B");
    }

    #[test]
    fn recursively_collects_games_and_keeps_the_first_duplicate() {
        let catalog = GameCatalog::from_response(&json!({
            "gamelist": {
                "pc": [
                    {"category": [{"game_id": "game-2", "game_name": "Zeta"}]},
                    {"game_id": "game-1", "game_name": "Alpha"},
                    {"game_id": "game-1", "game_name": "Duplicate"}
                ]
            },
            "zonelist": {},
            "serverlist": {}
        }))
        .expect("nested game catalog should parse");

        assert_eq!(catalog.games.len(), 2);
        assert_eq!(catalog.games[0].id, "game-1");
        assert_eq!(catalog.games[0].name, "Alpha");
        assert_eq!(catalog.games[1].id, "game-2");
    }
}
