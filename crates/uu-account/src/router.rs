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

    pub async fn router_acc(&self, deviceinfo: Value) -> Result<Value, AccountError> {
        self.router_post(
            "acc",
            json!({
                "enable_stop_acc": true,
                "deviceinfo": deviceinfo,
            }),
        )
        .await
    }

    pub async fn router_stop_acc(&self, deviceinfo: Value) -> Result<Value, AccountError> {
        self.router_post("stop-acc", json!({ "deviceinfo": deviceinfo }))
            .await
    }

    pub async fn router_acc_mode_setting(&self, setting: Value) -> Result<(), AccountError> {
        let result = self
            .router_post(
                "acc-mode-setting",
                json!({ "acc_mode": "game", "game_mode_setting": [setting] }),
            )
            .await?;
        check_ok(&result, "acc mode setting")
    }

    pub async fn unbind_router(&self) -> Result<(), AccountError> {
        let session = self
            .router_session
            .as_deref()
            .ok_or_else(|| AccountError::Response("router session is missing".to_string()))?;
        let result = self.plain_post_no_body("unbind", session).await?;
        check_ok(&result, "unbind router")
    }

    async fn router_post(&self, path: &str, payload: Value) -> Result<Value, AccountError> {
        let session = self
            .router_session
            .as_deref()
            .ok_or_else(|| AccountError::Response("router session is missing".to_string()))?;
        self.plain_post_with_router_session(path, payload, Some(session))
            .await
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::AccountClient;
    use crate::AccountError;

    #[tokio::test]
    async fn router_operations_fail_before_network_when_session_is_missing() {
        let mut client = AccountClient::new("device-id".to_string());

        assert!(matches!(
            client.router_userinfo().await,
            Err(AccountError::Response(message)) if message.contains("router session is missing")
        ));
        assert!(matches!(
            client.router_devices().await,
            Err(AccountError::Response(message)) if message.contains("router session is missing")
        ));
        assert!(matches!(
            client.router_game_list("pc").await,
            Err(AccountError::Response(message)) if message.contains("router session is missing")
        ));
        assert!(matches!(
            client.unbind_router().await,
            Err(AccountError::Response(message)) if message.contains("router session is missing")
        ));
        assert!(matches!(
            client.router_acc(json!({})).await,
            Err(AccountError::Response(message)) if message.contains("router session is missing")
        ));
        assert!(matches!(
            client
                .bind_router("openwrt", "aa:bb:cc:dd:ee:ff", "OpenWrt")
                .await,
            Err(AccountError::Response(message)) if message.contains("account is not logged in")
        ));
    }
}
