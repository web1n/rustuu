use serde_json::Value;

use super::error::TproxyAuthError;
use super::login::{TPROXY_ENCRYPT_AES_GCM, TPROXY_ENCRYPT_PLAIN};
use crate::tproxy_frame::TproxyFrame;

/// The server-to-client authentication response packet type.
pub const TPROXY_AUTH_RESPONSE_TYPE: u8 = 1;

/// Unpack exactly one complete outer frame.
///
/// Unlike the low-level stream decoder, this function rejects trailing bytes;
/// callers that read from a stream should use `TproxyFrameCodec` instead.
pub fn unpack_frame(input: &[u8]) -> Result<TproxyFrame, TproxyAuthError> {
    let frame_len = TproxyFrame::frame_len(input)?.ok_or(TproxyAuthError::Truncated {
        needed: 3,
        actual: input.len(),
    })?;
    if input.len() > frame_len {
        return Err(TproxyAuthError::TrailingBytes {
            frame_len,
            actual: input.len(),
        });
    }
    Ok(TproxyFrame::decode(input)?)
}

/// A capability set negotiated by the TPROXY authentication response.
///
/// The fields are optional because the confirmed response parser only makes
/// `result` mandatory; absent capability fields are kept distinguishable from
/// an explicit false value.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TproxyAuthCapabilities {
    pub support_kcp: Option<bool>,
    pub support_pure_grp: Option<bool>,
    pub support_grp_conv: Option<bool>,
    pub support_channel_quality_report: Option<bool>,
}

/// Parsed TPROXY authentication response.
#[derive(Debug, Clone, PartialEq)]
pub struct TproxyAuthResponse {
    pub result: i64,
    pub session_id: Option<u32>,
    pub support_kcp: Option<bool>,
    pub support_pure_grp: Option<bool>,
    pub support_grp_conv: Option<bool>,
    pub support_channel_quality_report: Option<bool>,
    /// Kept as JSON because the response representation is not fully closed
    /// (the observed XOR form is a string, while numeric forms also occur in
    /// related UU responses).
    pub encrypt_method: Option<Value>,
    pub encrypt_key: Option<String>,
}

impl TproxyAuthResponse {
    pub fn capabilities(&self) -> TproxyAuthCapabilities {
        TproxyAuthCapabilities {
            support_kcp: self.support_kcp,
            support_pure_grp: self.support_pure_grp,
            support_grp_conv: self.support_grp_conv,
            support_channel_quality_report: self.support_channel_quality_report,
        }
    }

    /// Return the first byte of the observed XOR key representation.
    pub fn xor_key(&self) -> Option<u8> {
        let method = self.encrypt_method.as_ref()?;
        let is_xor = method
            .as_str()
            .map(|value| value.eq_ignore_ascii_case("xor"))
            .unwrap_or(false);
        if !is_xor {
            return None;
        }
        self.encrypt_key.as_deref()?.as_bytes().first().copied()
    }

    /// Validate the post-authentication encryption negotiation without
    /// silently turning a malformed XOR response into an unencrypted stream.
    pub fn checked_xor_key(&self) -> Result<u8, TproxyAuthError> {
        let Some(method) = self.encrypt_method.as_ref() else {
            return Ok(0);
        };
        if let Some(method) = method.as_str() {
            if !method.eq_ignore_ascii_case("xor") {
                return Err(TproxyAuthError::UnsupportedEncryptionName(
                    method.to_owned(),
                ));
            }
            return self
                .encrypt_key
                .as_deref()
                .and_then(|key| key.as_bytes().first().copied())
                .ok_or(TproxyAuthError::MissingXorKey);
        }
        if method.as_u64() == Some(0) {
            return Ok(0);
        }
        Err(TproxyAuthError::InvalidField("encrypt_method"))
    }
}

/// Parse a JSON authentication response payload.
pub fn parse_auth_response(payload: &[u8]) -> Result<TproxyAuthResponse, TproxyAuthError> {
    let value: Value = serde_json::from_slice(payload)?;
    let object = value
        .as_object()
        .ok_or(TproxyAuthError::JsonObjectRequired)?;

    let result = object
        .get("result")
        .and_then(Value::as_i64)
        .ok_or(TproxyAuthError::InvalidField("result"))?;

    let session_id = optional_u32(object.get("session_id"), "session_id")?;
    let support_kcp = optional_flag(object.get("support_kcp"), "support_kcp")?;
    let support_pure_grp = optional_flag(object.get("support_pure_grp"), "support_pure_grp")?;
    let support_grp_conv = optional_flag(object.get("support_grp_conv"), "support_grp_conv")?;
    let support_channel_quality_report = optional_flag(
        object.get("support_channel_quality_report"),
        "support_channel_quality_report",
    )?;
    let encrypt_method = object.get("encrypt_method").cloned();
    let encrypt_key = object
        .get("encrypt_key")
        .map(|value| {
            value
                .as_str()
                .map(str::to_owned)
                .ok_or(TproxyAuthError::InvalidField("encrypt_key"))
        })
        .transpose()?;

    Ok(TproxyAuthResponse {
        result,
        session_id,
        support_kcp,
        support_pure_grp,
        support_grp_conv,
        support_channel_quality_report,
        encrypt_method,
        encrypt_key,
    })
}

/// Unpack and parse one plaintext authentication response frame.
pub fn decode_auth_response(input: &[u8]) -> Result<TproxyAuthResponse, TproxyAuthError> {
    decode_auth_response_with_key(input, None)
}

/// Unpack and parse one authentication response, decrypting method 2 with the
/// supplied AES-128-GCM key. Method 0 is parsed directly; method 1 remains
/// unsupported as confirmed by the native implementation.
pub fn decode_auth_response_with_key(
    input: &[u8],
    key: Option<&[u8; 16]>,
) -> Result<TproxyAuthResponse, TproxyAuthError> {
    let frame = unpack_frame(input)?;
    if frame.packet_type != TPROXY_AUTH_RESPONSE_TYPE {
        return Err(TproxyAuthError::UnexpectedPacketType {
            expected: TPROXY_AUTH_RESPONSE_TYPE,
            actual: frame.packet_type,
        });
    }
    match frame.encrypt_method {
        TPROXY_ENCRYPT_PLAIN => parse_auth_response(&frame.body),
        TPROXY_ENCRYPT_AES_GCM => {
            let key = key.ok_or(TproxyAuthError::MissingEncryptionKey)?;
            let payload = uu_crypto::tproxy_gcm::decrypt(&frame.body, key)?;
            parse_auth_response(&payload)
        }
        method => Err(TproxyAuthError::UnsupportedEncryptionMethod(method)),
    }
}

fn optional_u32(
    value: Option<&Value>,
    field: &'static str,
) -> Result<Option<u32>, TproxyAuthError> {
    value
        .map(|value| {
            value
                .as_u64()
                .and_then(|value| u32::try_from(value).ok())
                .ok_or(TproxyAuthError::InvalidField(field))
        })
        .transpose()
}

fn optional_flag(
    value: Option<&Value>,
    field: &'static str,
) -> Result<Option<bool>, TproxyAuthError> {
    value
        .map(|value| {
            value
                .as_bool()
                .or_else(|| value.as_u64().map(|number| number != 0))
                .ok_or(TproxyAuthError::InvalidField(field))
        })
        .transpose()
}
