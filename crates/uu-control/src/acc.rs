mod diagnostics;
mod models;
mod parser;
mod wire;

pub use models::{
    AccLogin, AccServer, AccTproxyLogin, AccTproxyServer, BoundUserSnapshot, SniIpKeySnapshot,
};

use crate::error::ControlError;
use wire::{encode_bytes, encode_field, encode_varint_field, first_bytes, parse_fields, text};

#[derive(Clone)]
pub struct AccSnapshot {
    pub mid: Option<String>,
    pub device_mac: Option<String>,
    pub game_id: Option<String>,
    pub servers: Vec<AccServer>,
    pub tproxy_servers: Vec<AccTproxyServer>,
    pub routelist_count: usize,
    pub sni_hosts: Vec<String>,
    pub resolve_domains: Vec<String>,
    pub dual_channel: Option<bool>,
    pub game: Option<String>,
    pub zone: Option<String>,
    pub update_sni_port: Option<u16>,
    reply_mid: Option<Vec<u8>>,
    device_info: Option<Vec<u8>>,
    username: Option<String>,
    password: Option<String>,
}

#[derive(Debug, Clone)]
struct Field {
    number: u32,
    wire: u8,
    value: Vec<u8>,
}
