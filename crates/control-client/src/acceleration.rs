use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::{ControlClient, ControlClientError, GameCatalog};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StartAccelerationRequest {
    pub platform: String,
    pub device_type: String,
    pub device_mac: String,
    pub game_id: String,
    pub zone_id: String,
    pub server_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StopAccelerationRequest {
    pub device_mac: String,
}

impl ControlClient {
    /// Requests acceleration through the router API; the server dispatches the
    /// actual acceleration command to the router control session.
    pub async fn start_acceleration(
        &self,
        catalog: &GameCatalog,
        request: &StartAccelerationRequest,
    ) -> Result<Value, ControlClientError> {
        validate_start(request)?;
        let (game, zone, server) = select_acceleration_target(catalog, request)?;
        let server_id = server.map(|server| server.id.clone());
        let server_name = server.map(|server| server.name.clone());
        let deviceinfo = self.device_info(&request.device_mac).await?;
        let setting = json!({
            "key": format!("{}-{}", request.device_type, request.device_mac),
            "key_type": "device",
            "acc_mode": "game",
            "game_id": game.id,
            "game_name": game.name,
            "zone_id": zone.id,
            "zone_name": zone.name,
            "zone_auto": zone.zone_auto,
            "server_id": server_id,
            "server_name": server_name,
            "server_auto": zone.server_auto,
        });

        self.account
            .router_acc_mode_setting(setting)
            .await
            .map_err(ControlClientError::from_setting_error)?;
        let response = self.account.router_acc(deviceinfo).await?;
        ensure_success("router_acc", response)
    }

    /// Requests stop through the router API; the server dispatches the stop
    /// command to the router control session.
    pub async fn stop_acceleration(
        &self,
        request: &StopAccelerationRequest,
    ) -> Result<Value, ControlClientError> {
        if request.device_mac.trim().is_empty() {
            return Err(ControlClientError::Validation(
                "device MAC must not be empty".into(),
            ));
        }
        let deviceinfo = self.device_info(&request.device_mac).await?;
        let response = self.account.router_stop_acc(deviceinfo).await?;
        ensure_success("router_stop_acc", response)
    }
}

fn validate_start(request: &StartAccelerationRequest) -> Result<(), ControlClientError> {
    let fields = [
        ("platform", request.platform.as_str()),
        ("device type", request.device_type.as_str()),
        ("device MAC", request.device_mac.as_str()),
        ("game ID", request.game_id.as_str()),
        ("zone ID", request.zone_id.as_str()),
    ];
    if let Some((name, _)) = fields.iter().find(|(_, value)| value.trim().is_empty()) {
        return Err(ControlClientError::Validation(format!(
            "{name} must not be empty"
        )));
    }
    Ok(())
}

fn select_acceleration_target<'a>(
    catalog: &'a GameCatalog,
    request: &StartAccelerationRequest,
) -> Result<
    (
        &'a crate::GameOption,
        &'a crate::ZoneOption,
        Option<&'a crate::ServerOption>,
    ),
    ControlClientError,
> {
    let game = catalog
        .find_game(&request.game_id)
        .ok_or_else(|| ControlClientError::Validation("selected game was not found".into()))?;
    let zone = game
        .zones
        .iter()
        .find(|zone| zone.id == request.zone_id)
        .ok_or_else(|| ControlClientError::Validation("selected zone was not found".into()))?;
    let server = match request.server_id.as_deref() {
        Some(server_id) => Some(
            zone.servers
                .iter()
                .find(|server| server.id == server_id)
                .ok_or_else(|| {
                    ControlClientError::Validation("selected server was not found".into())
                })?,
        ),
        None => zone.servers.first(),
    };
    Ok((game, zone, server))
}

fn ensure_success(operation: &str, response: Value) -> Result<Value, ControlClientError> {
    let status = response
        .get("status")
        .and_then(Value::as_str)
        .unwrap_or_default();
    if !status.eq_ignore_ascii_case("ok") {
        return Err(ControlClientError::server_failed(operation, response));
    }
    Ok(response)
}

#[cfg(test)]
mod tests {
    use super::{
        ensure_success, select_acceleration_target, validate_start, StartAccelerationRequest,
    };
    use crate::{ControlClientError, GameCatalog, GameOption, ServerOption, ZoneOption};
    use serde_json::json;

    fn catalog() -> GameCatalog {
        GameCatalog {
            games: vec![GameOption {
                id: "game-1".into(),
                name: "Game".into(),
                icon_url: None,
                large_icon_url: None,
                support_fence_mode: 0,
                zones: vec![ZoneOption {
                    id: "zone-1".into(),
                    name: "Zone".into(),
                    server_id: None,
                    server_name: None,
                    servers: vec![ServerOption {
                        id: "server-1".into(),
                        name: "Server".into(),
                    }],
                    server_auto: false,
                    zone_auto: false,
                }],
            }],
        }
    }

    fn request(game_id: &str, zone_id: &str, server_id: Option<&str>) -> StartAccelerationRequest {
        StartAccelerationRequest {
            platform: "pc".into(),
            device_type: "windows".into(),
            device_mac: "AA:BB:CC:DD:EE:FF".into(),
            game_id: game_id.into(),
            zone_id: zone_id.into(),
            server_id: server_id.map(str::to_string),
        }
    }

    #[test]
    fn rejects_blank_required_fields_and_stale_catalog_selections() {
        let catalog = catalog();

        let mut missing_platform = request("game-1", "zone-1", None);
        missing_platform.platform.clear();
        let mut missing_device_type = request("game-1", "zone-1", None);
        missing_device_type.device_type.clear();
        let mut missing_device_mac = request("game-1", "zone-1", None);
        missing_device_mac.device_mac = " ".into();
        let blank_requests = [
            (request(" ", "zone-1", None), "game ID"),
            (request("game-1", "\t", None), "zone ID"),
            (missing_platform, "platform"),
            (missing_device_type, "device type"),
            (missing_device_mac, "device MAC"),
        ];
        for (request, expected) in blank_requests {
            let error = validate_start(&request).unwrap_err();
            assert!(
                matches!(error, ControlClientError::Validation(message) if message.contains(expected))
            );
        }

        for (request, expected) in [
            (
                request("missing-game", "zone-1", None),
                "selected game was not found",
            ),
            (
                request("game-1", "missing-zone", None),
                "selected zone was not found",
            ),
            (
                request("game-1", "zone-1", Some("missing-server")),
                "selected server was not found",
            ),
        ] {
            let error = select_acceleration_target(&catalog, &request).unwrap_err();
            assert!(
                matches!(error, ControlClientError::Validation(message) if message == expected)
            );
        }
    }

    #[test]
    fn failed_status_is_structured() {
        let error = ensure_success(
            "router_acc",
            json!({ "status": "failed", "message": "router rejected request" }),
        )
        .expect_err("failed response must be an error");
        assert!(matches!(
            error,
            ControlClientError::ServerFailed { operation, message, .. }
                if operation == "router_acc" && message == "router rejected request"
        ));
    }

    #[test]
    fn non_ok_status_is_not_treated_as_success() {
        let error = ensure_success(
            "router_acc",
            json!({
                "status": "other_router_accing",
                "message": "请停止另一台路由设备加速后再重新加速"
            }),
        )
        .expect_err("every non-ok status must be an error");
        assert!(matches!(
            error,
            ControlClientError::ServerFailed { operation, message, .. }
                if operation == "router_acc"
                    && message == "请停止另一台路由设备加速后再重新加速"
        ));
    }

    #[test]
    fn success_status_is_case_insensitive_and_preserves_response() {
        let response = json!({"status": "OK", "result": {"accepted": true}});
        assert_eq!(
            ensure_success("router_acc", response.clone()).unwrap(),
            response
        );
    }

    #[test]
    fn missing_status_is_a_structured_server_failure() {
        let error = ensure_success("router_stop_acc", json!({"message": "missing status"}))
            .expect_err("responses without a success status must fail");
        assert!(matches!(
            error,
            ControlClientError::ServerFailed { operation, message, .. }
                if operation == "router_stop_acc" && message == "missing status"
        ));
    }
}
