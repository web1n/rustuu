use serde_json::{json, Value};

use crate::client::AccountClient;
use crate::error::AccountError;
use crate::transport::check_session_status;

impl AccountClient {
    pub async fn request_verification_code(
        &mut self,
        phone: &str,
        country: &str,
    ) -> Result<(), AccountError> {
        self.session = None;
        self.request("auth", None).await?;
        self.request(
            "code",
            Some(json!({
                "country_code": country,
                "mobile": phone,
                "type": 0,
                "for": 0,
                "times": 0
            })),
        )
        .await?;
        Ok(())
    }

    pub async fn login(
        &mut self,
        phone: &str,
        country: &str,
        code: &str,
    ) -> Result<Value, AccountError> {
        let result = self
            .request(
                "account/login",
                Some(json!({
                    "country_code": country,
                    "mobile": phone,
                    "code": code
                })),
            )
            .await?;
        if self.session.is_none() {
            return Err(AccountError::Response(
                "account/login did not return Ntes-UU".to_string(),
            ));
        }
        Ok(result)
    }

    pub async fn bind_router(
        &mut self,
        router_type: &str,
        router_mac: &str,
        router_model: &str,
    ) -> Result<(), AccountError> {
        let session = self
            .session
            .as_deref()
            .ok_or_else(|| AccountError::Response("account is not logged in".to_string()))?;
        let result = self
            .plain_post_with_router_session(
                "sess",
                json!({ "type": router_type, "sn": router_mac }),
                self.router_session.as_deref(),
            )
            .await?;
        let bind_session = result
            .get("sess")
            .and_then(Value::as_str)
            .ok_or_else(|| AccountError::Response("/api/sess has no sess".to_string()))?;
        self.router_session = Some(bind_session.to_string());
        let result = self
            .plain_post(
                "login-uu-sess",
                json!({ "uu_sess_id": session, "router_model": router_model }),
                &[("sess", bind_session)],
            )
            .await?;
        crate::transport::check_ok(&result, "bind router")
    }

    pub async fn check_router_session(
        &mut self,
        router_type: &str,
        router_sn: &str,
    ) -> Result<bool, AccountError> {
        let result = self
            .plain_post_with_router_session(
                "sess",
                json!({ "type": router_type, "sn": router_sn }),
                self.router_session.as_deref(),
            )
            .await?;
        check_session_status(&result)?;
        let session = result
            .get("sess")
            .and_then(Value::as_str)
            .ok_or_else(|| AccountError::Response("/api/sess has no sess".to_string()))?;
        self.router_session = Some(session.to_string());
        Ok(result
            .get("uu_logged_in")
            .and_then(Value::as_bool)
            .unwrap_or(false))
    }
}
