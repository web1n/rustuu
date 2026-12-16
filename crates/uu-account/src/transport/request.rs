use std::fmt::Write;

use base64::{engine::general_purpose::STANDARD, Engine};
use md5::{Digest, Md5};
use reqwest::header::{HeaderMap, HeaderValue, CONTENT_TYPE};
use serde_json::Value;

use crate::client::AccountClient;
use crate::crypto::{decrypt, device_key, encrypt, quote, shift, unix_seconds, APP_KEY};
use crate::error::AccountError;

use super::{check_ok, BASE_URL};

const BUNDLE_ID: &str = "com.netease.uurouter";
const APP_VERSION: &str = "6.5.3";
const APP_VERSION_CODE: &str = "645";

impl AccountClient {
    pub(crate) async fn request(
        &mut self,
        path: &str,
        payload: Option<Value>,
    ) -> Result<Value, AccountError> {
        self.request_at(BASE_URL, path, payload).await
    }

    async fn request_at(
        &mut self,
        base_url: &str,
        path: &str,
        payload: Option<Value>,
    ) -> Result<Value, AccountError> {
        let body = payload
            .map(|value| serde_json::to_string(&value))
            .transpose()?;
        let seed = unix_seconds();
        let mut sign_source = format!("seed={seed}&key={APP_KEY}");
        if let Some(body) = &body {
            write!(sign_source, "&post_content={}", quote(body))
                .map_err(|_| AccountError::Crypto)?;
        }
        let mut headers = HeaderMap::new();
        headers.insert("SystemType", HeaderValue::from_static("android"));
        headers.insert("SystemVersion", HeaderValue::from_static("37"));
        // The account API's original header format is unconventional: AppVersion carries the
        // numeric code, while AppVersionCode carries the dotted version string.
        headers.insert("AppVersionCode", HeaderValue::from_static(APP_VERSION));
        headers.insert("AppVersion", HeaderValue::from_static(APP_VERSION_CODE));
        headers.insert("BundleId", HeaderValue::from_static(BUNDLE_ID));
        headers.insert("Channel", HeaderValue::from_static("official"));
        headers.insert("Locale", HeaderValue::from_static("zh_CN"));
        headers.insert(
            CONTENT_TYPE,
            HeaderValue::from_static("text/plain; charset=utf-8"),
        );
        headers.insert(
            "EAD",
            HeaderValue::try_from(shift(&self.device_id))
                .map_err(|_| AccountError::Response("invalid EAD".to_string()))?,
        );
        headers.insert(
            "Seed",
            HeaderValue::try_from(seed.to_string())
                .map_err(|_| AccountError::Response("invalid Seed".to_string()))?,
        );
        headers.insert(
            "Sign",
            HeaderValue::try_from(format!("{:X}", Md5::digest(sign_source.as_bytes())))
                .map_err(|_| AccountError::Response("invalid Sign".to_string()))?,
        );
        if let Some(session) = &self.session {
            headers.insert(
                "Ntes-UU",
                HeaderValue::try_from(session)
                    .map_err(|_| AccountError::Response("invalid session header".to_string()))?,
            );
        }
        let body = body
            .map(|value| encrypt(value.as_bytes(), &device_key(&self.device_id)))
            .transpose()?
            .map(|value| STANDARD.encode(value))
            .unwrap_or_default();
        let url = format!("{base_url}/app/{path}");
        let client = self.http_client_for_url(&url).await?;
        let request = client.post(url.as_str()).headers(headers).body(body);
        let response = self.send_http(request, "POST", path, &url).await?;
        if response.status() == reqwest::StatusCode::UNAUTHORIZED
            || response.status() == reqwest::StatusCode::FORBIDDEN
        {
            return Err(AccountError::SessionExpired);
        }
        if let Some(session) = response.headers().get("Ntes-UU") {
            self.session = Some(
                session
                    .to_str()
                    .map_err(|_| AccountError::Response("invalid Ntes-UU response".to_string()))?
                    .to_string(),
            );
        }
        let encrypted = response
            .headers()
            .get("Encryption")
            .and_then(|value| value.to_str().ok())
            .map(|value| !value.eq_ignore_ascii_case("false"))
            .unwrap_or(false);
        let body = response.bytes().await?;
        let body = if encrypted {
            let body = STANDARD.decode(body)?;
            decrypt(&body, &device_key(&self.device_id))?
        } else {
            body.to_vec()
        };
        let result: Value = serde_json::from_slice(&body)
            .map_err(|error| AccountError::Response(error.to_string()))?;
        check_ok(&result, path)?;
        Ok(result)
    }
}

#[cfg(test)]
mod tests;
