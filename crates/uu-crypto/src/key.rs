use thiserror::Error;

#[derive(Debug, Error, PartialEq, Eq)]
pub enum KeyError {
    #[error("endpoint is empty")]
    Empty,
}

pub fn normalize_mainlink_key(endpoint: &str) -> Result<[u8; 16], KeyError> {
    if endpoint.is_empty() {
        return Err(KeyError::Empty);
    }
    let mut expanded = [0u8; 32];
    let mut scratch = [0u8; 32];
    let mut length = endpoint.len();
    let copied = length.min(expanded.len());
    expanded[..copied].copy_from_slice(&endpoint.as_bytes()[..copied]);
    while length < 16 {
        let encoded_len = length * 2;
        hex::encode_to_slice(&expanded[..length], &mut scratch[..encoded_len])
            .expect("hex output buffer has exactly twice the input length");
        expanded[..encoded_len].copy_from_slice(&scratch[..encoded_len]);
        length = encoded_len;
    }
    let mut output = [0u8; 16];
    output.copy_from_slice(&expanded[..16]);
    Ok(output)
}

#[cfg(test)]
mod tests {
    use super::{normalize_mainlink_key, KeyError};

    #[test]
    fn preserves_short_endpoint_hex_expansion() {
        assert_eq!(
            normalize_mainlink_key("1.2.3.4:5556").unwrap(),
            *b"312e322e332e343a"
        );
    }

    #[test]
    fn keeps_long_endpoint_bytes() {
        assert_eq!(
            normalize_mainlink_key("1234567890123456").unwrap(),
            *b"1234567890123456"
        );
    }

    #[test]
    fn rejects_empty_endpoint() {
        assert_eq!(normalize_mainlink_key(""), Err(KeyError::Empty));
    }
}
