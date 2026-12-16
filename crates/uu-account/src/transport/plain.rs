use serde_json::Value;

use crate::client::AccountClient;
use crate::error::AccountError;

use super::headers::{add_headers, common_headers, router_headers};
use super::BASE_URL;

impl AccountClient {
    pub(crate) async fn plain_post(
        &self,
        path: &str,
        payload: Value,
        extra_headers: &[(&str, &str)],
    ) -> Result<Value, AccountError> {
        let mut headers = common_headers();
        add_headers(&mut headers, extra_headers)?;
        let url = format!("{BASE_URL}/api/{path}");
        let client = self.http_client_for_url(&url).await?;
        let request = client.post(url.as_str()).headers(headers).json(&payload);
        let response = self.send_http(request, "POST", path, &url).await?;
        decode_json(response).await
    }

    pub(crate) async fn plain_post_with_router_session(
        &self,
        path: &str,
        payload: Value,
        session: Option<&str>,
    ) -> Result<Value, AccountError> {
        let headers = match session {
            Some(session) => router_headers(session)?,
            None => common_headers(),
        };
        let url = format!("{BASE_URL}/api/{path}");
        let client = self.http_client_for_url(&url).await?;
        let request = client.post(url.as_str()).headers(headers).json(&payload);
        let response = self.send_http(request, "POST", path, &url).await?;
        decode_json(response).await
    }

    pub(crate) async fn plain_post_no_body(
        &self,
        path: &str,
        session: &str,
    ) -> Result<Value, AccountError> {
        let url = format!("{BASE_URL}/api/{path}");
        let client = self.http_client_for_url(&url).await?;
        let request = client.post(url.as_str()).headers(router_headers(session)?);
        let response = self.send_http(request, "POST", path, &url).await?;
        decode_json(response).await
    }
}

pub(crate) async fn decode_json(response: reqwest::Response) -> Result<Value, AccountError> {
    let status = response.status();
    let body = response.bytes().await?;
    if status == reqwest::StatusCode::UNAUTHORIZED || status == reqwest::StatusCode::FORBIDDEN {
        return Err(AccountError::SessionExpired);
    }
    serde_json::from_slice(&body).map_err(|error| AccountError::Response(error.to_string()))
}

pub(crate) fn check_ok(value: &Value, action: &str) -> Result<(), AccountError> {
    check_session_status(value)?;
    if value.get("status").and_then(Value::as_str) == Some("ok") {
        Ok(())
    } else {
        let message = ["message", "msg", "error"]
            .iter()
            .filter_map(|key| value.get(*key).and_then(Value::as_str))
            .find(|message| !message.trim().is_empty())
            .map(str::to_string);
        Err(AccountError::ApiFailure {
            action: action.to_string(),
            status: value
                .get("status")
                .and_then(Value::as_str)
                .unwrap_or("unknown")
                .to_string(),
            message,
            response: value.clone(),
        })
    }
}

pub(crate) fn check_session_status(value: &Value) -> Result<(), AccountError> {
    let status = value
        .get("status")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_ascii_lowercase();
    let code = value
        .get("code")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_ascii_lowercase();
    let message = ["message", "msg", "error"]
        .iter()
        .filter_map(|key| value.get(*key).and_then(Value::as_str))
        .collect::<Vec<_>>()
        .join(" ")
        .to_ascii_lowercase();
    if [
        "not_login",
        "not_logged_in",
        "login_required",
        "session_expired",
        "invalid_sess",
        "sess_invalid",
        "unauthorized",
    ]
    .contains(&status.as_str())
        || [
            "not_login",
            "not_logged_in",
            "session_expired",
            "invalid_sess",
        ]
        .contains(&code.as_str())
        || message.contains("session expired")
        || message.contains("invalid sess")
        || message.contains("not login")
    {
        return Err(AccountError::SessionExpired);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::{check_ok, check_session_status};
    use crate::AccountError;

    #[test]
    fn session_expiry_is_recognized_from_status_code_and_message() {
        for value in [
            json!({"status": "NOT_LOGIN"}),
            json!({"code": "session_expired"}),
            json!({"msg": "invalid sess token"}),
        ] {
            assert!(matches!(
                check_session_status(&value),
                Err(AccountError::SessionExpired)
            ));
        }
        assert!(check_session_status(&json!({"status": "ok"})).is_ok());
    }

    #[test]
    fn successful_api_status_must_be_exactly_ok() {
        assert!(check_ok(&json!({"status": "ok"}), "action").is_ok());
        assert!(matches!(
            check_ok(&json!({"status": "other_actioning"}), "action"),
            Err(AccountError::ApiFailure { status, .. }) if status == "other_actioning"
        ));
        assert!(matches!(
            check_ok(&json!({}), "action"),
            Err(AccountError::ApiFailure { status, .. }) if status == "unknown"
        ));
    }
}
