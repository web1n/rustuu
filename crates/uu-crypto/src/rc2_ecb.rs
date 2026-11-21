use ecb::cipher::{block_padding::Pkcs7, BlockModeDecrypt, BlockModeEncrypt, KeyInit};
use ecb::{Decryptor, Encryptor};
use rc2::Rc2;
use thiserror::Error;

const BLOCK_SIZE: usize = 8;

#[derive(Debug, Error, PartialEq, Eq)]
pub enum Rc2Error {
    #[error("ciphertext is not block aligned")]
    Unaligned,
    #[error("invalid PKCS#7 padding")]
    InvalidPadding,
}

pub fn encrypt(plain: &[u8], key: &[u8; 16]) -> Vec<u8> {
    // Rc2::new_from_slice uses key.len() * 8 as the effective size; this
    // 16-byte key therefore preserves the protocol's 128-bit setting.
    Encryptor::<Rc2>::new_from_slice(key)
        .expect("16-byte RC2 key is valid")
        .encrypt_padded_vec::<Pkcs7>(plain)
}

pub fn decrypt(ciphertext: &[u8], key: &[u8; 16]) -> Result<Vec<u8>, Rc2Error> {
    if ciphertext.is_empty() || !ciphertext.len().is_multiple_of(BLOCK_SIZE) {
        return Err(Rc2Error::Unaligned);
    }
    Decryptor::<Rc2>::new_from_slice(key)
        .map_err(|_| Rc2Error::InvalidPadding)?
        .decrypt_padded_vec::<Pkcs7>(ciphertext)
        .map_err(|_| Rc2Error::InvalidPadding)
}

#[cfg(test)]
mod tests {
    use super::{decrypt, encrypt, Rc2Error};

    #[test]
    fn matches_the_rfc_2268_128_bit_zero_block_vector() {
        let key = [
            0x88, 0xbc, 0xa9, 0x0e, 0x90, 0x87, 0x5a, 0x7f, 0x0f, 0x79, 0xc3, 0x84, 0x62, 0x7b,
            0xaf, 0xb2,
        ];
        let ciphertext = encrypt(&[0; 8], &key);

        // RFC 2268's 128-bit effective-key vector. The wrapper appends a full
        // PKCS#7 block when the input is aligned, so the known raw block is
        // the first half of the result.
        assert_eq!(
            &ciphertext[..8],
            &[0x22, 0x69, 0x55, 0x2a, 0xb0, 0xf8, 0x5c, 0xa6]
        );
        assert_eq!(ciphertext.len(), 16);
        assert_eq!(decrypt(&ciphertext, &key).unwrap(), [0; 8]);
    }

    #[test]
    fn rejects_empty_unaligned_and_invalid_pkcs7_ciphertext() {
        let key = [
            0x88, 0xbc, 0xa9, 0x0e, 0x90, 0x87, 0x5a, 0x7f, 0x0f, 0x79, 0xc3, 0x84, 0x62, 0x7b,
            0xaf, 0xb2,
        ];
        assert_eq!(decrypt(&[], &key), Err(Rc2Error::Unaligned));
        assert_eq!(decrypt(&[0; 7], &key), Err(Rc2Error::Unaligned));

        // This fixed RC2 block decrypts to eight zero bytes. It is block
        // aligned but cannot be valid PKCS#7 padded input.
        assert_eq!(
            decrypt(&[0x22, 0x69, 0x55, 0x2a, 0xb0, 0xf8, 0x5c, 0xa6], &key),
            Err(Rc2Error::InvalidPadding)
        );
    }
}
