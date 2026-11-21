use bytes::Bytes;
use serde::Serialize;

use super::error::TproxyAuthError;
use crate::tproxy_frame::TproxyFrame;

/// The login packet type observed for the target-bearing TCP-channel branch.
pub const TPROXY_TARGET_LOGIN_TYPE: u8 = 0;
/// The ordinary TPROXY bridge login packet type.
pub const TPROXY_LOGIN_TYPE: u8 = 0x12;

/// Plain JSON in the outer TPROXY frame.
pub const TPROXY_ENCRYPT_PLAIN: u8 = 0;
/// AES-128-ECB, which the native implementation reports as unsupported.
pub const TPROXY_ENCRYPT_AES_ECB: u8 = 1;
/// AES-128-GCM, with `[iv_len=16][iv][ciphertext][tag]` payloads.
pub const TPROXY_ENCRYPT_AES_GCM: u8 = 2;

/// The native login formatter's maximum JSON payload size.
pub const TPROXY_LOGIN_JSON_MAX_LEN: usize = 4092;

#[derive(Serialize)]
struct LoginJson<'a> {
    username: &'a str,
    password: &'a str,
    game_id: &'a str,
    is_p2p_game: u32,
    encrypt_on: u32,
    platform: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    target_addr: Option<&'a str>,
    support_kcp: u32,
    support_pure_grp: u32,
    server_id: &'a str,
    support_channel_quality_report: u32,
    support_grp_conv: u32,
}

/// The two confirmed packet types used to select a TPROXY login branch.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum TproxyLoginPacketType {
    Target = TPROXY_TARGET_LOGIN_TYPE,
    Ordinary = TPROXY_LOGIN_TYPE,
}

impl TproxyLoginPacketType {
    pub const fn as_u8(self) -> u8 {
        self as u8
    }
}

/// The confirmed fields of a TPROXY login JSON object.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TproxyLogin {
    pub username: String,
    pub password: String,
    pub game_id: String,
    pub is_p2p_game: u32,
    pub encrypt_on: u32,
    pub support_kcp: u32,
    pub support_pure_grp: u32,
    pub server_id: String,
    /// Present for target TCP login (`Target`, outer type `0x00`).
    pub target_addr: Option<String>,
    pub support_channel_quality_report: u32,
    pub support_grp_conv: u32,
}

impl TproxyLogin {
    /// Encode the login JSON without adding any unconfirmed fields.
    pub fn encode_json(&self) -> Result<Bytes, TproxyAuthError> {
        encode_login_json(self)
    }

    /// Encode a plaintext login request in the selected outer frame branch.
    pub fn encode_frame(
        &self,
        packet_type: TproxyLoginPacketType,
    ) -> Result<Bytes, TproxyAuthError> {
        encode_login_frame(self, packet_type)
    }

    /// Encode an AES-128-GCM login request using the existing crypto crate.
    pub fn encode_encrypted_frame(
        &self,
        packet_type: TproxyLoginPacketType,
        key: &[u8; 16],
    ) -> Result<Bytes, TproxyAuthError> {
        encode_login_frame_gcm(self, packet_type, key)
    }
}

/// Build the exact JSON payload used by the TPROXY login formatter.
pub fn encode_login_json(login: &TproxyLogin) -> Result<Bytes, TproxyAuthError> {
    // Struct declaration order preserves the confirmed native JSON field
    // order while serde_json writes directly into one byte buffer.
    let json = serde_json::to_vec(&LoginJson {
        username: &login.username,
        password: &login.password,
        game_id: &login.game_id,
        is_p2p_game: login.is_p2p_game,
        encrypt_on: login.encrypt_on,
        platform: "router",
        target_addr: login.target_addr.as_deref(),
        support_kcp: login.support_kcp,
        support_pure_grp: login.support_pure_grp,
        server_id: &login.server_id,
        support_channel_quality_report: login.support_channel_quality_report,
        support_grp_conv: login.support_grp_conv,
    })?;
    if json.len() > TPROXY_LOGIN_JSON_MAX_LEN {
        return Err(TproxyAuthError::JsonPayloadTooLarge(json.len()));
    }
    Ok(Bytes::from(json))
}

/// Combine an already prepared payload with a TPROXY outer frame.
pub fn encode_frame(
    packet_type: u8,
    encrypt_method: u8,
    payload: impl Into<Bytes>,
) -> Result<Bytes, TproxyAuthError> {
    Ok(TproxyFrame::new(packet_type, encrypt_method, payload).encode()?)
}

/// Encode a plaintext JSON login request. The confirmed login packet types are
/// target-bearing (0) and ordinary (0x12).
pub fn encode_login_frame(
    login: &TproxyLogin,
    packet_type: TproxyLoginPacketType,
) -> Result<Bytes, TproxyAuthError> {
    let payload = encode_login_json(login)?;
    encode_frame(packet_type.as_u8(), TPROXY_ENCRYPT_PLAIN, payload)
}

/// Encode an AES-128-GCM login request. The key derivation, when needed, is
/// intentionally left to the caller because the peer-address normalization is
/// outside this protocol crate.
pub fn encode_login_frame_gcm(
    login: &TproxyLogin,
    packet_type: TproxyLoginPacketType,
    key: &[u8; 16],
) -> Result<Bytes, TproxyAuthError> {
    let payload = encode_login_json(login)?;
    let encrypted = uu_crypto::tproxy_gcm::encrypt(&payload, key);
    encode_frame(packet_type.as_u8(), TPROXY_ENCRYPT_AES_GCM, encrypted)
}
