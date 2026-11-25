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

impl AccSnapshot {
    pub fn stop_device_mac(body: &[u8]) -> Result<Option<String>, ControlError> {
        let fields = parse_fields(body)?;
        let device = first_bytes(&fields, 2);
        let device_fields = device.as_deref().and_then(|value| parse_fields(value).ok());
        Ok(device_fields
            .as_deref()
            .and_then(|value| first_bytes(value, 2))
            .map(|value| text(&value)))
    }

    pub fn login_for_server(&self, index: usize) -> Result<AccLogin, ControlError> {
        let server = self
            .servers
            .get(index)
            .ok_or_else(|| ControlError::Acc(format!("server index {index} is out of range")))?;
        let (username, password, game_id) = self.login_credentials()?;
        let control_port = server
            .control_port
            .or_else(|| server.data_port.map(|port| port.saturating_add(100)))
            .ok_or_else(|| ControlError::Acc("server has no 101xx control port".to_string()))?;
        Ok(AccLogin {
            host: server.host,
            control_port,
            username,
            password,
            game_id,
            server_id: server
                .server_id
                .clone()
                .ok_or_else(|| ControlError::Acc("server has no server_id".to_string()))?,
        })
    }

    pub fn tproxy_login_for_server(&self, index: usize) -> Result<AccTproxyLogin, ControlError> {
        let server = self.tproxy_servers.get(index).ok_or_else(|| {
            ControlError::Acc(format!("TPROXY server index {index} is out of range"))
        })?;
        let (username, password, game_id) = self.login_credentials()?;
        let server_id = server
            .server_id
            .clone()
            .ok_or_else(|| ControlError::Acc("TPROXY server has no server_id".to_string()))?;
        Ok(AccTproxyLogin {
            host: server.host,
            port: server.port,
            username,
            password,
            game_id,
            server_id,
        })
    }

    pub(crate) fn reply_body(&self, result: u32) -> Vec<u8> {
        let mut output = Vec::new();
        if let Some(mid) = &self.reply_mid {
            encode_bytes(&mut output, 1, mid);
        }
        if let Some(device_info) = &self.device_info {
            let mut device_fields = parse_fields(device_info).unwrap_or_default();
            device_fields.retain(|field| field.number != 5);
            let mut device = Vec::new();
            for field in device_fields {
                encode_field(&mut device, &field);
            }
            encode_varint_field(&mut device, 5, u64::from(result == 0));
            encode_bytes(&mut output, 2, &device);
        }
        encode_varint_field(&mut output, 3, u64::from(result));
        output
    }

    fn login_credentials(&self) -> Result<(String, String, String), ControlError> {
        let username = self
            .username
            .clone()
            .ok_or_else(|| ControlError::Acc("Acc has no username".to_string()))?;
        let password = self
            .password
            .clone()
            .ok_or_else(|| ControlError::Acc("Acc has no password".to_string()))?;
        let game_id = self
            .game_id
            .clone()
            .ok_or_else(|| ControlError::Acc("Acc has no game_id".to_string()))?;
        Ok((username, password, game_id))
    }
}

#[cfg(test)]
mod tests;
