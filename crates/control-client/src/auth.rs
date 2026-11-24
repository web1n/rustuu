use serde_json::Value;

use crate::validation::{validate_country, validate_phone, validate_verification_code};
use crate::{ControlClient, ControlClientError};

#[derive(Debug, Clone)]
pub struct LoginResponse {
    pub raw: Value,
}

impl ControlClient {
    pub async fn request_verification_code(
        &mut self,
        phone: &str,
        country: &str,
    ) -> Result<(), ControlClientError> {
        validate_country(country)?;
        validate_phone(phone)?;
        self.account
            .request_verification_code(phone, country)
            .await?;
        Ok(())
    }

    pub async fn login(
        &mut self,
        phone: &str,
        country: &str,
        code: &str,
    ) -> Result<LoginResponse, ControlClientError> {
        validate_country(country)?;
        validate_phone(phone)?;
        validate_verification_code(code)?;
        let raw = self.account.login(phone, country, code).await?;
        Ok(LoginResponse { raw })
    }

    pub async fn user_info(&self) -> Result<Value, ControlClientError> {
        Ok(self.account.router_userinfo().await?)
    }
}
