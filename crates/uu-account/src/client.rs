use reqwest::Client;

use crate::error::AccountError;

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
            .no_proxy();
        uu_net::reqwest_client_for_url(builder, url)
            .await
            .map_err(AccountError::Network)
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
