use std::net::IpAddr;

use ring::aead::{self, Aad, LessSafeKey, Nonce, UnboundKey};
use ring::rand::{SecureRandom, SystemRandom};

use crate::config::RawConfig;
use crate::error::ChannelError;
use crate::raw_channel::RawChannel;
use crate::stream::XorStream;

impl RawChannel {
    pub async fn open_update_sni(
        config: &RawConfig,
        matched_ip: IpAddr,
        domain: &str,
        original_port: u16,
        port_offset: i32,
        sni_key: u8,
    ) -> Result<XorStream, ChannelError> {
        let update_port = update_sni_port(config, port_offset)?;
        // The router path connects to the selected BoundUser SNI peer.
        let peer_host = matched_ip.to_string();
        // The router native `on_client_read` path uses channel +0x13 for
        // both payload directions. The mainlink/session XOR key belongs to
        // command-8/9 framing and must not be mixed into the 55 55 payload.
        // The ordinary `!` route is FUN_0052d1e0 -> FUN_0059b9d8 (return 2).
        // FUN_0059b9d8 snapshots channel+0x5a before replacing that field
        // with Acc field 23, so the 55 55 header carries the original target
        // port (normally 443). The offset is only the fallback connection
        // port when field 23 is absent; it is not added to this header port.
        let header_target_port = original_port;
        tracing::debug!(
            peer_host = %peer_host,
            peer_port = update_port,
            matched_ip = %matched_ip,
            domain,
            original_port,
            header_target_port,
            update_port,
            absolute_update_port = config.update_sni_port,
            sni_key_present = sni_key != 0,
            "Opening update-SNI data channel"
        );
        // The native router path creates a TCP client directly to the
        // update-SNI peer. It does not prepend the ordinary 100xx command-8
        // handshake; that handshake belongs to the normal raw channel.
        let stream = uu_net::connect_tcp(&peer_host, update_port, config.connect_timeout)
            .await
            .map_err(ChannelError::Connect)?;

        let header =
            encode_update_sni_header(matched_ip, domain, update_port, header_target_port, sni_key)?;
        tracing::debug!(
            header_len = header.len(),
            "Update-SNI peer connected; header deferred until first payload"
        );
        // The native router sends the header in the same write turn as the
        // first TLS payload: header first, then XOR'd payload. Keeping the
        // header pending avoids presenting a header-only connection to peers
        // that validate the two pieces as one initial request.
        Ok(XorStream::with_pending_header(stream, sni_key, header))
    }
}

fn apply_port_offset(port: u16, offset: i32) -> Result<u16, ChannelError> {
    let routed = i64::from(port) + i64::from(offset);
    u16::try_from(routed).map_err(|_| ChannelError::InvalidPort)
}

fn update_sni_port(config: &RawConfig, port_offset: i32) -> Result<u16, ChannelError> {
    match config.update_sni_port {
        Some(port) if port != 0 => Ok(port),
        _ => apply_port_offset(443, port_offset),
    }
}

fn encode_update_sni_header(
    matched_ip: IpAddr,
    domain: &str,
    update_port: u16,
    original_port: u16,
    xor_key: u8,
) -> Result<Vec<u8>, ChannelError> {
    if !matched_ip.is_ipv4() {
        return Err(ChannelError::HeaderEncryption);
    }
    // FUN_0059b9d8 assigns its second argument into the temporary address
    // string before FUN_005752d0 encrypts it. For the ordinary `!` route that
    // argument is the matched table string (the domain, not the IP). The
    // native helper prefixes the encrypted value with a fixed 0x0c nonce
    // length byte, then nonce + ciphertext + tag.
    let address = encrypt_update_sni_address(matched_ip, domain, update_port)?;
    if address.len() > u8::MAX as usize {
        return Err(ChannelError::HeaderEncryption);
    }
    let mut header = Vec::with_capacity(7 + address.len());
    header.extend_from_slice(&[0x55, 0x55, 0x01, 0x01]);
    header.extend_from_slice(&original_port.to_be_bytes());
    header.push(address.len() as u8);
    header.extend_from_slice(&address);
    uu_crypto::xor::apply(&mut header, xor_key);
    Ok(header)
}

fn encrypt_update_sni_address(
    matched_ip: IpAddr,
    domain: &str,
    update_port: u16,
) -> Result<Vec<u8>, ChannelError> {
    let key_text = format!("{matched_ip}:{update_port}");
    let mut key_material = [b'U'; 16];
    let key_text = key_text.as_bytes();
    let length = key_text.len().min(key_material.len());
    key_material[..length].copy_from_slice(&key_text[..length]);

    let unbound = UnboundKey::new(&aead::AES_128_GCM, &key_material)
        .map_err(|_| ChannelError::HeaderEncryption)?;
    let key = LessSafeKey::new(unbound);
    let mut iv = [0u8; 12];
    SystemRandom::new()
        .fill(&mut iv)
        .map_err(|_| ChannelError::HeaderEncryption)?;
    let nonce = Nonce::assume_unique_for_key(iv);
    let mut ciphertext = domain.as_bytes().to_vec();
    key.seal_in_place_append_tag(nonce, Aad::empty(), &mut ciphertext)
        .map_err(|_| ChannelError::HeaderEncryption)?;

    let mut output = Vec::with_capacity(1 + iv.len() + ciphertext.len());
    output.push(0x0c);
    output.extend_from_slice(&iv);
    output.extend_from_slice(&ciphertext);
    Ok(output)
}

#[cfg(test)]
mod tests;
