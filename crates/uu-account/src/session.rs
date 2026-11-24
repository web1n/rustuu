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

}
