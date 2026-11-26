//! Acc mainlink candidate setup and raw channel configuration.

use std::time::Duration;

use tokio::time::timeout;
use uu_channel::{RawConfig, TcpChannelMode};
use uu_mainlink::{
    LoginCredentials, LoginOptions, MainlinkClient, MainlinkConfig, MainlinkTransport,
};

use crate::error::RuntimeError;

pub(crate) async fn open_acc_sessions(
    snapshot: &uu_control::AccSnapshot,
    max_attempts: usize,
    node_timeout: Duration,
) -> (Vec<MainlinkClient>, Vec<RawConfig>) {
    let mut clients = Vec::new();
    let mut configs = Vec::new();
    tracing::debug!(
        server_count = snapshot.servers.len(),
        "Processing Acc node candidates"
    );
    for (index, server) in snapshot.servers.iter().take(max_attempts).enumerate() {
        tracing::debug!(
            index,
            host = %server.host,
            data_port = ?server.data_port,
            control_port = ?server.control_port,
            server_id = ?server.server_id,
            "Connecting Acc mainlink"
        );
        match timeout(node_timeout, open_acc_session(snapshot, index)).await {
            Ok(Ok((client, raw_config))) => {
                tracing::debug!(index, "Acc mainlink session ready");
                clients.push(client);
                configs.push(raw_config);
            }
            Ok(Err(error)) => {
                tracing::warn!(index, error = %error, "Acc node unavailable");
            }
            Err(_) => {
                tracing::warn!(index, timeout = ?node_timeout, "Acc node setup timed out");
            }
        }
    }
    (clients, configs)
}

async fn open_acc_session(
    snapshot: &uu_control::AccSnapshot,
    index: usize,
) -> Result<(MainlinkClient, RawConfig), RuntimeError> {
    let login = snapshot.login_for_server(index)?;
    let server = snapshot
        .servers
        .get(index)
        .ok_or_else(|| RuntimeError::Session("Acc server index is out of range".to_string()))?;
    let data_port = server
        .data_port
        .ok_or_else(|| RuntimeError::Session("Acc server has no 100xx data port".to_string()))?;
    let client = MainlinkClient::connect(MainlinkConfig {
        host: login.host.to_string(),
        port: login.control_port,
        login: LoginCredentials {
            username: login.username,
            password: login.password,
            game_id: login.game_id,
            server_id: login.server_id,
        },
        options: LoginOptions::default(),
        transport: MainlinkTransport::TlsPinned,
        server_name: Some(login.host.to_string()),
        random_prefix: true,
    })
    .await?;
    tracing::debug!(
        index,
        host = %login.host,
        control_port = login.control_port,
        "Acc mainlink TCP connected"
    );
    let mut client = client;
    let response = client.next_response().await?;
    let metadata = response.login_metadata()?;
    let result = metadata.result()?;
    tracing::debug!(
        index,
        command = response.command,
        field2 = ?response.field2,
        result,
        payload_len = response.payload.len(),
        "Received Acc mainlink login reply"
    );
    if result != 0 {
        return Err(RuntimeError::Session(format!(
            "mainlink login returned result {result}"
        )));
    }
    let session_id = metadata.session_id()?;
    let xor_key = metadata.xor_key().unwrap_or(0);
    let udp_capabilities = metadata.udp_capabilities().clone();
    tracing::debug!(
        index,
        session_id_present = true,
        xor_key_present = xor_key != 0,
        ?udp_capabilities,
        "Acc mainlink login accepted"
    );
    tracing::debug!(
        index,
        update_sni_port = snapshot.update_sni_port,
        "Loaded update-SNI peer"
    );
    Ok((
        client,
        RawConfig {
            data_host: login.host.to_string(),
            data_port,
            tcp_channel_mode: if snapshot.dual_channel == Some(true) {
                TcpChannelMode::DualRaw
            } else {
                TcpChannelMode::LegacyRaw
            },
            update_sni_port: snapshot.update_sni_port,
            session_id,
            xor_key,
            connect_timeout: Duration::from_secs(3),
            udp_over_tcp: udp_capabilities.udp_over_tcp,
            udp_header_extend_size: udp_capabilities.udp_header_extend_size,
            udp_use_new_proto: udp_capabilities.use_new_udp_proto,
        },
    ))
}
