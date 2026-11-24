mod acceleration;
mod auth;
mod binding;
mod catalog;
mod error;
mod validation;

pub use acceleration::{StartAccelerationRequest, StopAccelerationRequest};
pub use auth::LoginResponse;
pub use binding::{DeviceSelection, RouterBinding, SessionStatus};
pub use catalog::{GameCatalog, GameOption, SavedSelection, ServerOption, ZoneOption};
pub use error::ControlClientError;

use uu_account::AccountClient;

/// UI-independent client for account and router control-plane APIs.
pub struct ControlClient {
    account: AccountClient,
}

impl ControlClient {
    pub fn new(device_id: impl Into<String>) -> Self {
        Self {
            account: AccountClient::new(device_id.into()),
        }
    }

    pub fn router_session(&self) -> Option<&str> {
        self.account.router_session()
    }

    pub fn clear_sessions(&mut self) {
        self.account.clear_sessions();
    }

    pub fn with_router_session(self, session: Option<String>) -> Self {
        Self {
            account: self.account.with_router_session(session),
        }
    }
}
