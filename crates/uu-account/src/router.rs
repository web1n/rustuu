use serde_json::{json, Value};

use crate::catalog::{GameCatalog, SavedSelection};
use crate::client::AccountClient;
use crate::crypto::unix_seconds;
use crate::error::AccountError;
use crate::transport::{check_ok, decode_json, router_headers, BASE_URL};

impl AccountClient {
    pub async fn router_userinfo(&self) -> Result<Value, AccountError> {
        let session = self
            .router_session
            .as_deref()
            .ok_or_else(|| AccountError::Response("router session is missing".to_string()))?;
        let url = format!("{BASE_URL}/api/userinfo");
        let client = self.http_client_for_url(&url).await?;
        let result = decode_json(
            client
                .get(url)
                .headers(router_headers(session)?)
                .send()
                .await?,
        )
        .await?;
        check_ok(&result, "userinfo")?;
        Ok(result)
    }

    pub async fn router_devices(&self) -> Result<Vec<Value>, AccountError> {
        let result = self.router_devices_response().await?;
        Ok(result
            .get("devices")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default())
    }

    pub async fn router_device_selection(
        &self,
        device_type: &str,
        mac: &str,
    ) -> Result<Option<SavedSelection>, AccountError> {
        let result = self.router_devices_response().await?;
        let key = format!("{}-{}", device_type, mac.to_ascii_lowercase());
        Ok(result
            .get("game_mode_setting")
            .and_then(|value| value.get("device_setting"))
            .and_then(|value| value.get(key))
            .and_then(SavedSelection::from_value))
    }

    async fn router_devices_response(&self) -> Result<Value, AccountError> {
        let session = self
            .router_session
            .as_deref()
            .ok_or_else(|| AccountError::Response("router session is missing".to_string()))?;
        let url = format!("{BASE_URL}/api/devices/?t={}", unix_seconds());
        let client = self.http_client_for_url(&url).await?;
        let result = decode_json(
            client
                .get(url)
                .headers(router_headers(session)?)
                .send()
                .await?,
        )
        .await?;
        check_ok(&result, "devices")?;
        Ok(result)
    }

    pub async fn router_game_list(&self, platform: &str) -> Result<Value, AccountError> {
        let session = self
            .router_session
            .as_deref()
            .ok_or_else(|| AccountError::Response("router session is missing".to_string()))?;
        let url = format!("{BASE_URL}/api/gamelist");
        let client = self.http_client_for_url(&url).await?;
        let result = decode_json(
            client
                .get(url)
                .query(&[("platform", platform)])
                .headers(router_headers(session)?)
                .send()
                .await?,
        )
        .await?;
        check_ok(&result, "game list")?;
        Ok(result)
    }

    pub async fn router_game_catalog(&self, platform: &str) -> Result<GameCatalog, AccountError> {
        let result = self.router_game_list(platform).await?;
        GameCatalog::from_response(&result)
    }

}
