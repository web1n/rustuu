use std::net::Ipv4Addr;

use prost::Message;
use uu_proto::generated::BoundUser;

use crate::error::ControlError;

#[derive(Debug, Clone)]
pub struct AccServer {
    pub host: Ipv4Addr,
    pub data_port: Option<u16>,
    pub control_port: Option<u16>,
    pub server_id: Option<String>,
}

#[derive(Debug, Clone)]
pub struct AccTproxyServer {
    pub host: Ipv4Addr,
    pub port: u16,
    pub ping_server: Option<Ipv4Addr>,
    pub online: Option<bool>,
    pub netask_port: Option<u16>,
    pub tls_port: Option<u16>,
    pub quic_port: Option<u16>,
    pub server_id: Option<String>,
    pub carrier_name: Option<String>,
    pub mode: Option<u32>,
    pub line: Option<u32>,
}

#[derive(Debug, Clone)]
pub struct SniIpKeySnapshot {
    pub ip: Option<String>,
    pub key: Option<i32>,
}

#[derive(Debug, Clone)]
pub struct BoundUserSnapshot {
    pub mid: Option<String>,
    pub sni_encrypt_port_offset: Option<i32>,
    pub sni_ip_keys: Vec<SniIpKeySnapshot>,
    pub pre_acc_domains: Vec<String>,
    pub pre_acc_extra: Option<String>,
    pub is_bound: Option<bool>,
}

impl BoundUserSnapshot {
    pub fn parse(body: &[u8]) -> Result<Self, ControlError> {
        let message = BoundUser::decode(body)
            .map_err(|error| ControlError::Proto(format!("BoundUser decode failed: {error}")))?;
        Ok(Self {
            mid: message.mid,
            sni_encrypt_port_offset: message.sni_encrypt_port_offset,
            sni_ip_keys: message
                .sni_ip_keys
                .into_iter()
                .map(|entry| SniIpKeySnapshot {
                    ip: entry.ip,
                    key: entry.key,
                })
                .collect(),
            pre_acc_domains: message.pre_acc_domains,
            pre_acc_extra: message.pre_acc_extra,
            is_bound: message.is_bound,
        })
    }
}

#[derive(Clone)]
pub struct AccLogin {
    pub host: Ipv4Addr,
    pub control_port: u16,
    pub username: String,
    pub password: String,
    pub game_id: String,
    pub server_id: String,
}

#[derive(Clone)]
pub struct AccTproxyLogin {
    pub host: Ipv4Addr,
    pub port: u16,
    pub username: String,
    pub password: String,
    pub game_id: String,
    pub server_id: String,
}
