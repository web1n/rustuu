mod error;
mod login;
mod response;

pub use error::TproxyAuthError;
pub use login::{
    encode_frame, encode_login_frame, encode_login_frame_gcm, encode_login_json, TproxyLogin,
    TproxyLoginPacketType, TPROXY_ENCRYPT_AES_ECB, TPROXY_ENCRYPT_AES_GCM, TPROXY_ENCRYPT_PLAIN,
    TPROXY_LOGIN_JSON_MAX_LEN, TPROXY_LOGIN_TYPE, TPROXY_TARGET_LOGIN_TYPE,
};
pub use response::{
    decode_auth_response, decode_auth_response_with_key, parse_auth_response, unpack_frame,
    TproxyAuthCapabilities, TproxyAuthResponse, TPROXY_AUTH_RESPONSE_TYPE,
};

#[cfg(test)]
mod tests;
