use super::*;
use uu_channel::TproxyLoginEncryption;
use uu_proto::tproxy_auth::{TproxyLogin, TproxyLoginPacketType};

mod basic;
mod native_udp;
mod tcp_fallback;

fn login() -> TproxyLogin {
    TproxyLogin {
        username: "runtime-user".into(),
        password: "runtime-password".into(),
        game_id: "runtime-game".into(),
        is_p2p_game: 0,
        encrypt_on: 1,
        support_kcp: 0,
        support_pure_grp: 0,
        server_id: "runtime-server".into(),
        target_addr: None,
        support_channel_quality_report: 0,
        support_grp_conv: 0,
    }
}
