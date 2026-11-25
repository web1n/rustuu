use serde::Serialize;

use crate::error::MainlinkError;

#[derive(Debug, Clone)]
pub struct LoginCredentials {
    pub username: String,
    pub password: String,
    pub game_id: String,
    pub server_id: String,
}

#[derive(Debug, Clone)]
pub struct LoginOptions {
    pub session_id: u64,
    pub is_p2p_game: u32,
    pub tcp_proxy_encrypt_on: u32,
    pub need_udp_reconnect: Option<u32>,
    pub udp_header_extend_size: Option<u32>,
    pub channel_quality_report_max_count: Option<u32>,
    pub use_new_udp_proto: Option<u32>,
    pub support_kcp: Option<u32>,
    pub support_pure_grp: Option<u32>,
    pub support_grp_conv: Option<u32>,
    pub support_channel_quality_report: Option<u32>,
}

impl Default for LoginOptions {
    fn default() -> Self {
        Self {
            session_id: 0,
            is_p2p_game: 0,
            tcp_proxy_encrypt_on: 1,
            need_udp_reconnect: None,
            udp_header_extend_size: None,
            channel_quality_report_max_count: None,
            use_new_udp_proto: None,
            support_kcp: None,
            support_pure_grp: None,
            support_grp_conv: None,
            support_channel_quality_report: None,
        }
    }
}

#[derive(Serialize)]
struct LoginBody<'a> {
    username: &'a str,
    password: &'a str,
    session_id: u64,
    is_p2p_game: u32,
    game_id: &'a str,
    tcp_proxy_encrypt_on: u32,
    server_id: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    need_udp_reconnect: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    udp_header_extend_size: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    channel_quality_report_max_count: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    support_channel_quality_report: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    use_new_udp_proto: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    support_kcp: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    support_pure_grp: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    support_grp_conv: Option<u32>,
}

pub(crate) fn encode_login(
    credentials: &LoginCredentials,
    options: &LoginOptions,
) -> Result<Vec<u8>, MainlinkError> {
    let body = LoginBody {
        username: &credentials.username,
        password: &credentials.password,
        session_id: options.session_id,
        is_p2p_game: options.is_p2p_game,
        game_id: &credentials.game_id,
        tcp_proxy_encrypt_on: options.tcp_proxy_encrypt_on,
        server_id: &credentials.server_id,
        need_udp_reconnect: options.need_udp_reconnect,
        udp_header_extend_size: options.udp_header_extend_size,
        channel_quality_report_max_count: options.channel_quality_report_max_count,
        support_channel_quality_report: options
            .support_channel_quality_report
            .or_else(|| options.channel_quality_report_max_count.map(|_| 1)),
        use_new_udp_proto: options.use_new_udp_proto,
        support_kcp: options.support_kcp,
        support_pure_grp: options.support_pure_grp,
        support_grp_conv: options.support_grp_conv,
    };
    serde_json::to_vec(&body).map_err(MainlinkError::Encode)
}

#[cfg(test)]
mod tests {
    use super::{encode_login, LoginCredentials, LoginOptions};

    fn credentials() -> LoginCredentials {
        LoginCredentials {
            username: "user".to_owned(),
            password: "pass".to_owned(),
            game_id: "game".to_owned(),
            server_id: "server".to_owned(),
        }
    }

    #[test]
    fn login_omits_unset_capabilities_and_preserves_field_order() {
        assert_eq!(
            std::str::from_utf8(&encode_login(&credentials(), &LoginOptions::default()).unwrap())
                .unwrap(),
            r#"{"username":"user","password":"pass","session_id":0,"is_p2p_game":0,"game_id":"game","tcp_proxy_encrypt_on":1,"server_id":"server"}"#
        );
    }

    #[test]
    fn quality_report_support_defaults_from_max_count_but_explicit_false_wins() {
        let options = LoginOptions {
            channel_quality_report_max_count: Some(4),
            ..LoginOptions::default()
        };
        let payload: serde_json::Value =
            serde_json::from_slice(&encode_login(&credentials(), &options).unwrap()).unwrap();
        assert_eq!(payload["channel_quality_report_max_count"], 4);
        assert_eq!(payload["support_channel_quality_report"], 1);

        let options = LoginOptions {
            support_channel_quality_report: Some(0),
            ..options
        };
        let payload: serde_json::Value =
            serde_json::from_slice(&encode_login(&credentials(), &options).unwrap()).unwrap();
        assert_eq!(payload["support_channel_quality_report"], 0);
    }
}
