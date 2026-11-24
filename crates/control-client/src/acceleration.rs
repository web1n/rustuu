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
