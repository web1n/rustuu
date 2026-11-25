use std::sync::Arc;
use std::time::Duration;

use reqwest::{redirect::Policy, Client};
use tokio_rustls::rustls::{ClientConfig, RootCertStore};
use tokio_rustls::TlsConnector;

use crate::error::ControlError;

const UU_WHOAMI_URL: &str = "https://whoami.nie.netease.com/v1";
const UU_WHOAMI_USER_AGENT: &str = "okhttp/4.9.2";
const UU_WHOAMI_TOKEN: &str = "token.PrdkAfGROQQ9";

pub(crate) fn tls_connector() -> TlsConnector {
    let _ = tokio_rustls::rustls::crypto::ring::default_provider().install_default();
    let roots = RootCertStore::from_iter(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
    let config = ClientConfig::builder()
        .with_root_certificates(roots)
        .with_no_client_auth();
    TlsConnector::from(Arc::new(config))
}

pub(crate) async fn load_whoami() -> Result<String, ControlError> {
    let client = whoami_client().await?;
    let response = client
        .get(UU_WHOAMI_URL)
        .header("x-auth-product", "uu")
        .header("x-auth-token", UU_WHOAMI_TOKEN)
        .header("user-agent", UU_WHOAMI_USER_AGENT)
        .send()
        .await
        .map_err(|error| ControlError::Whoami(format!("HTTP request failed: {error}")))?;
    if !response.status().is_success() {
        return Err(ControlError::Whoami(response.status().to_string()));
    }
    let body = response
        .bytes()
        .await
        .map_err(|error| ControlError::Whoami(format!("HTTP body failed: {error}")))?;
    let value: serde_json::Value = serde_json::from_slice(&body)
        .map_err(|error| ControlError::Whoami(format!("invalid JSON: {error}")))?;
    if value.get("payload").is_none() || value.get("sig").is_none() {
        return Err(ControlError::Whoami(
            "response does not contain payload and sig".to_string(),
        ));
    }
    String::from_utf8(body.to_vec()).map_err(|error| ControlError::Whoami(error.to_string()))
}

async fn whoami_client() -> Result<Client, ControlError> {
    uu_net::reqwest_client_for_url(
        Client::builder()
            .dns_resolver(uu_net::doh_resolver())
            .no_proxy()
            .https_only(true)
            .http1_only()
            .redirect(Policy::none())
            .connect_timeout(Duration::from_secs(3))
            .timeout(Duration::from_secs(5)),
        UU_WHOAMI_URL,
    )
    .await
    .map_err(|error| ControlError::Whoami(format!("HTTP client setup failed: {error}")))
}
