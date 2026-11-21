use aes_gcm::aead::generic_array::typenum::U16;
use aes_gcm::aead::generic_array::GenericArray;
use aes_gcm::aead::rand_core::RngCore;
use aes_gcm::aead::{Aead, KeyInit, OsRng};
use aes_gcm::aes::Aes128;
use aes_gcm::AesGcm;
use thiserror::Error;

pub const IV_LEN: usize = 16;
pub const TAG_LEN: usize = 16;

const IV_LEN_FIELD_LEN: usize = 1;
const MIN_ENCRYPTED_LEN: usize = IV_LEN_FIELD_LEN + IV_LEN + TAG_LEN;

type TproxyAes128Gcm = AesGcm<Aes128, U16>;

#[derive(Debug, Error, PartialEq, Eq)]
pub enum TproxyGcmError {
    #[error("encrypted payload is empty")]
    EmptyPayload,
    #[error("unsupported IV length {actual}; expected {expected}")]
    InvalidIvLength { actual: usize, expected: usize },
    #[error("encrypted payload is truncated: got {actual} bytes, need at least {minimum}")]
    Truncated { actual: usize, minimum: usize },
    #[error("AES-128-GCM authentication failed")]
    AuthenticationFailed,
}

/// Encrypt a TPROXY payload as `[iv_len=16][iv][ciphertext][tag]`.
pub fn encrypt(plaintext: &[u8], key: &[u8; 16]) -> Vec<u8> {
    let mut iv = [0u8; IV_LEN];
    OsRng.fill_bytes(&mut iv);
    encrypt_with_iv(plaintext, key, &iv)
}

/// Encrypt a TPROXY payload with a caller-supplied IV.
///
/// This is useful for deterministic protocol vectors; normal callers should use
/// [`encrypt`], which generates a fresh random IV for every payload.
pub fn encrypt_with_iv(plaintext: &[u8], key: &[u8; 16], iv: &[u8; IV_LEN]) -> Vec<u8> {
    let cipher = TproxyAes128Gcm::new_from_slice(key).expect("AES-128 key has a fixed length");
    let nonce = GenericArray::from_slice(iv);
    let ciphertext_and_tag = cipher
        .encrypt(nonce, plaintext)
        .expect("AES-GCM encryption cannot fail for an in-memory payload");

    let mut output = Vec::with_capacity(IV_LEN_FIELD_LEN + IV_LEN + ciphertext_and_tag.len());
    output.push(IV_LEN as u8);
    output.extend_from_slice(iv);
    output.extend_from_slice(&ciphertext_and_tag);
    output
}

/// Decrypt and authenticate a TPROXY payload in `[iv_len=16][iv][ciphertext][tag]` format.
pub fn decrypt(payload: &[u8], key: &[u8; 16]) -> Result<Vec<u8>, TproxyGcmError> {
    let Some(&iv_len) = payload.first() else {
        return Err(TproxyGcmError::EmptyPayload);
    };
    let iv_len = iv_len as usize;
    if iv_len != IV_LEN {
        return Err(TproxyGcmError::InvalidIvLength {
            actual: iv_len,
            expected: IV_LEN,
        });
    }
    if payload.len() < MIN_ENCRYPTED_LEN {
        return Err(TproxyGcmError::Truncated {
            actual: payload.len(),
            minimum: MIN_ENCRYPTED_LEN,
        });
    }

    let iv = &payload[IV_LEN_FIELD_LEN..IV_LEN_FIELD_LEN + IV_LEN];
    let ciphertext_and_tag = &payload[IV_LEN_FIELD_LEN + IV_LEN..];
    let cipher = TproxyAes128Gcm::new_from_slice(key).expect("AES-128 key has a fixed length");
    let nonce = GenericArray::from_slice(iv);

    cipher
        .decrypt(nonce, ciphertext_and_tag)
        .map_err(|_| TproxyGcmError::AuthenticationFailed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip_uses_the_confirmed_wire_layout() {
        let key = [0x11; 16];
        let iv = [0x22; IV_LEN];
        let plaintext = b"tproxy-auth";

        let encoded = encrypt_with_iv(plaintext, &key, &iv);

        assert_eq!(encoded[0], IV_LEN as u8);
        assert_eq!(&encoded[1..1 + IV_LEN], &iv);
        assert_eq!(encoded.len(), 1 + IV_LEN + plaintext.len() + TAG_LEN);
        assert_eq!(decrypt(&encoded, &key).unwrap(), plaintext);
    }

    #[test]
    fn rejects_invalid_iv_and_wrong_key() {
        let key = [0x33; 16];
        let mut invalid_iv = vec![15u8];
        invalid_iv.extend_from_slice(&[0; IV_LEN + TAG_LEN]);
        assert!(matches!(
            decrypt(&invalid_iv, &key),
            Err(TproxyGcmError::InvalidIvLength { actual: 15, .. })
        ));

        let encoded = encrypt_with_iv(b"payload", &key, &[0x44; IV_LEN]);
        assert_eq!(
            decrypt(&encoded, &[0x55; 16]),
            Err(TproxyGcmError::AuthenticationFailed)
        );
    }

    #[test]
    fn rejects_empty_truncated_and_tampered_payloads() {
        let key = [0x33; 16];
        assert_eq!(decrypt(&[], &key), Err(TproxyGcmError::EmptyPayload));

        for actual in 1..MIN_ENCRYPTED_LEN {
            let mut truncated = vec![0; actual];
            truncated[0] = IV_LEN as u8;
            assert_eq!(
                decrypt(&truncated, &key),
                Err(TproxyGcmError::Truncated {
                    actual,
                    minimum: MIN_ENCRYPTED_LEN,
                }),
                "unexpected result for {actual}-byte payload"
            );
        }

        let mut encoded = encrypt_with_iv(b"authenticated", &key, &[0x44; IV_LEN]);
        encoded[IV_LEN_FIELD_LEN + IV_LEN] ^= 1;
        assert_eq!(
            decrypt(&encoded, &key),
            Err(TproxyGcmError::AuthenticationFailed)
        );
    }
}
