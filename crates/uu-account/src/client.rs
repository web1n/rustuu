use reqwest::{Client, RequestBuilder, Response};

use crate::error::{error_causes, AccountError};

pub struct AccountClient {
    pub(crate) device_id: String,
    pub(crate) session: Option<String>,
    pub(crate) router_session: Option<String>,
}

impl AccountClient {
    pub fn new(device_id: String) -> Self {
        Self {
            device_id,
            session: None,
            router_session: None,
        }
    }

    pub(crate) async fn http_client_for_url(&self, url: &str) -> Result<Client, AccountError> {
        let builder = Client::builder()
            .timeout(std::time::Duration::from_secs(8))
            .dns_resolver(uu_net::doh_resolver())
            .no_proxy();
        uu_net::reqwest_client_for_url(builder, url)
            .await
            .map_err(AccountError::Network)
    }

    pub(crate) async fn send_http(
        &self,
        request: RequestBuilder,
        method: &str,
        path: &str,
        url: &str,
    ) -> Result<Response, AccountError> {
        request.send().await.map_err(|error| {
            let causes = error_causes(&error);
            tracing::error!(
                method,
                path,
                url,
                error = ?error,
                causes,
                "UU API HTTP request failed"
            );
            AccountError::from(error)
        })
    }

    pub fn with_router_session(mut self, session: Option<String>) -> Self {
        self.router_session = session;
        self
    }

    pub fn router_session(&self) -> Option<&str> {
        self.router_session.as_deref()
    }

    pub fn clear_sessions(&mut self) {
        self.session = None;
        self.router_session = None;
    }
}
