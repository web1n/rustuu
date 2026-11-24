use aes::Aes128;
use ecb::cipher::{block_padding::Pkcs7, BlockDecryptMut, BlockEncryptMut, KeyInit};
use ecb::{Decryptor, Encryptor};
use md5::{Digest, Md5};
use percent_encoding::{percent_encode, AsciiSet, NON_ALPHANUMERIC};

use crate::error::AccountError;

pub(crate) const APP_KEY: &str = "60c3ccbe5ad4748a579fa80fef7161a6";

pub(crate) fn device_key(device_id: &str) -> [u8; 16] {
    if device_id.len() >= 16 {
        let mut key = [0u8; 16];
        key.copy_from_slice(&device_id.as_bytes()[..16]);
        key
    } else {
        Md5::digest(device_id.as_bytes()).into()
    }
}

pub(crate) fn encrypt(value: &[u8], key: &[u8; 16]) -> Result<Vec<u8>, AccountError> {
    let cipher = Encryptor::<Aes128>::new_from_slice(key).map_err(|_| AccountError::Crypto)?;
    Ok(cipher.encrypt_padded_vec_mut::<Pkcs7>(value))
}

pub(crate) fn decrypt(value: &[u8], key: &[u8; 16]) -> Result<Vec<u8>, AccountError> {
    if value.is_empty() || !value.len().is_multiple_of(16) {
        return Err(AccountError::Crypto);
    }
    let cipher = Decryptor::<Aes128>::new_from_slice(key).map_err(|_| AccountError::Crypto)?;
    cipher
        .decrypt_padded_vec_mut::<Pkcs7>(value)
        .map_err(|_| AccountError::Crypto)
}

pub(crate) fn shift(value: &str) -> String {
    value
        .bytes()
        .map(|byte| match byte {
            b'a'..=b'z' => (b'a' + (byte - b'a' + 2) % 26) as char,
            b'A'..=b'Z' => (b'A' + (byte - b'A' + 2) % 26) as char,
            b'0'..=b'9' => (b'0' + (byte - b'0' + 2) % 10) as char,
            byte => byte as char,
        })
        .collect()
}

const POST_CONTENT_ENCODE_SET: &AsciiSet = &NON_ALPHANUMERIC
    .remove(b'-')
    .remove(b'.')
    .remove(b'/')
    .remove(b'_')
    .remove(b'~');

pub(crate) fn quote(value: &str) -> String {
    percent_encode(value.as_bytes(), POST_CONTENT_ENCODE_SET).to_string()
}

pub(crate) fn unix_seconds() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

#[cfg(test)]
mod tests {
    use super::{decrypt, device_key, encrypt, quote, shift};

    #[test]
    fn quote_preserves_the_signing_vector() {
        assert_eq!(
            quote("a b+c/%中文-_.~/"),
            "a%20b%2Bc/%25%E4%B8%AD%E6%96%87-_.~/"
        );
    }

    #[test]
    fn aes_ecb_matches_a_fixed_pkcs7_vector_and_rejects_malformed_ciphertext() {
        let key = *b"0123456789abcdef";
        let ciphertext = encrypt(b"hello world", &key).unwrap();
        assert_eq!(
            ciphertext,
            [
                0x81, 0x69, 0xbe, 0xd4, 0xef, 0x49, 0xa8, 0x87, 0x45, 0x59, 0xc5, 0xb2, 0x00, 0xda,
                0xad, 0xe7,
            ]
        );
        assert_eq!(decrypt(&ciphertext, &key).unwrap(), b"hello world");
        assert!(decrypt(&[], &key).is_err());
        assert!(decrypt(&ciphertext[..15], &key).is_err());
        assert!(decrypt(&[0; 16], &key).is_err());
    }

    #[test]
    fn device_key_uses_the_protocol_length_branch() {
        assert_eq!(
            device_key("abc"),
            [
                0x90, 0x01, 0x50, 0x98, 0x3c, 0xd2, 0x4f, 0xb0, 0xd6, 0x96, 0x3f, 0x7d, 0x28, 0xe1,
                0x7f, 0x72,
            ]
        );
        assert_eq!(device_key("0123456789abcdef-extra"), *b"0123456789abcdef");
    }

    #[test]
    fn shift_wraps_ascii_letters_and_digits() {
        assert_eq!(shift("Zz89-"), "Bb01-");
    }
}
