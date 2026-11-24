use crate::ControlClientError;

pub(crate) fn validate_country(country: &str) -> Result<(), ControlClientError> {
    if country == "86" {
        Ok(())
    } else {
        Err(ControlClientError::Validation(
            "Only country code 86 is supported".to_string(),
        ))
    }
}

pub(crate) fn validate_phone(phone: &str) -> Result<(), ControlClientError> {
    if phone.len() == 11 && phone.bytes().all(|byte| byte.is_ascii_digit()) {
        Ok(())
    } else {
        Err(ControlClientError::Validation(
            "Phone number must contain 11 digits".to_string(),
        ))
    }
}

pub(crate) fn validate_verification_code(code: &str) -> Result<(), ControlClientError> {
    if code.len() == 6 && code.bytes().all(|byte| byte.is_ascii_digit()) {
        Ok(())
    } else {
        Err(ControlClientError::Validation(
            "Verification code must contain 6 digits".to_string(),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::{validate_country, validate_phone, validate_verification_code};

    #[test]
    fn accepts_supported_phone_and_code() {
        assert!(validate_country("86").is_ok());
        assert!(validate_phone("13800138000").is_ok());
        assert!(validate_verification_code("123456").is_ok());
    }

    #[test]
    fn rejects_invalid_login_fields() {
        assert!(validate_country("1").is_err());
        assert!(validate_phone("1380013800").is_err());
        assert!(validate_verification_code("12345").is_err());
    }
}
