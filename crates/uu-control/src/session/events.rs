use prost::Message;
use std::sync::Arc;

use uu_proto::frame::Frame;
use uu_proto::generated::CheckBoundReply;

use crate::acc::{AccSnapshot, BoundUserSnapshot};
use crate::config::normalize_mac;
use crate::error::ControlError;
use crate::messages::MessageType;

use super::{ControlConnection, ControlEvent};

impl ControlConnection {
    pub async fn next_event(&mut self) -> Result<ControlEvent, ControlError> {
        let frame = self.next_frame().await?;
        self.process_frame(frame).await
    }

    pub(super) async fn process_frame(
        &mut self,
        frame: Frame,
    ) -> Result<ControlEvent, ControlError> {
        let message = MessageType::from_wire(frame.message_type);
        tracing::debug!(
            message_type = frame.message_type,
            ?message,
            body_len = frame.body.len(),
            "Received control frame"
        );
        match message {
            Some(MessageType::EchoReply) => {
                tracing::debug!(body_len = frame.body.len(), "Received EchoReply");
                Ok(ControlEvent::EchoReply)
            }
            Some(MessageType::Acc) => {
                tracing::info!(body_len = frame.body.len(), "Received Acc");
                self.process_acc(&frame).await
            }
            Some(MessageType::BoundUser) => self.process_bound_user(&frame),
            Some(MessageType::StopAcc) => {
                tracing::info!(body_len = frame.body.len(), "Received StopAcc");
                self.process_stop_acc(&frame)
            }
            Some(MessageType::CheckBoundReply) => {
                let bound = self.update_bound(&frame)?;
                tracing::debug!(bound, "Received CheckBoundReply");
                Ok(ControlEvent::BoundChanged(bound))
            }
            _ => {
                tracing::debug!(
                    message_type = frame.message_type,
                    body_len = frame.body.len(),
                    "Ignored unknown control message"
                );
                Ok(ControlEvent::Unknown(frame.message_type))
            }
        }
    }

    async fn process_acc(&mut self, frame: &Frame) -> Result<ControlEvent, ControlError> {
        let snapshot = AccSnapshot::parse(&frame.body)?;
        log_acc_snapshot(&snapshot, frame.body.len());

        if let Some(error) =
            device_mac_error(&self.virtual_device.mac, snapshot.device_mac.as_deref())
        {
            tracing::warn!(error, "Ignoring Acc for another device");
            self.send_acc_reply(&snapshot, 1).await?;
            return Ok(ControlEvent::Unknown(frame.message_type));
        }

        let snapshot = Arc::new(snapshot);
        self.current_acc = Some(Arc::clone(&snapshot));
        Ok(ControlEvent::AccUpdated(snapshot))
    }

    fn process_bound_user(&mut self, frame: &Frame) -> Result<ControlEvent, ControlError> {
        let snapshot = BoundUserSnapshot::parse(&frame.body)?;
        log_bound_user_snapshot(&snapshot, frame.body.len());
        let snapshot = Arc::new(snapshot);
        self.current_bound_user = Some(Arc::clone(&snapshot));
        Ok(ControlEvent::BoundUserUpdated(snapshot))
    }

    fn process_stop_acc(&mut self, frame: &Frame) -> Result<ControlEvent, ControlError> {
        let device_mac = AccSnapshot::stop_device_mac(&frame.body)?;
        tracing::debug!(device_mac = ?device_mac, "Parsed StopAcc");
        if let Some(error) = device_mac_error(&self.virtual_device.mac, device_mac.as_deref()) {
            tracing::warn!(error, "Ignoring StopAcc for another device");
            return Ok(ControlEvent::Unknown(frame.message_type));
        }

        self.current_acc = None;
        Ok(ControlEvent::StopAcc)
    }

    pub(super) fn update_bound(&mut self, frame: &Frame) -> Result<bool, ControlError> {
        let reply = CheckBoundReply::decode(frame.body.as_ref())
            .map_err(|error| ControlError::Proto(error.to_string()))?;
        let bound = reply.is_bound.unwrap_or(false);
        self.bound = Some(bound);
        Ok(bound)
    }
}

fn log_acc_snapshot(snapshot: &AccSnapshot, body_len: usize) {
    if !tracing::enabled!(tracing::Level::DEBUG) {
        return;
    }
    let update_sni_rules = snapshot
        .sni_hosts
        .iter()
        .filter(|value| value.trim_start().starts_with('!'))
        .cloned()
        .collect::<Vec<_>>();
    tracing::debug!(
        device_mac_present = snapshot.device_mac.is_some(),
        game = ?snapshot.game,
        routelist_count = snapshot.routelist_count,
        sni_host_count = snapshot.sni_hosts.len(),
        resolve_domain_count = snapshot.resolve_domains.len(),
        tproxy_server_count = snapshot.tproxy_servers.len(),
        update_sni_rule_count = update_sni_rules.len(),
        update_sni_rules = ?update_sni_rules,
        body_len,
        "Parsed Acc snapshot"
    );
}

fn log_bound_user_snapshot(snapshot: &BoundUserSnapshot, body_len: usize) {
    if !tracing::enabled!(tracing::Level::DEBUG) {
        return;
    }
    let sni_ips = snapshot
        .sni_ip_keys
        .iter()
        .filter_map(|entry| entry.ip.as_deref())
        .collect::<Vec<_>>();
    tracing::debug!(
        sni_encrypt_port_offset = ?snapshot.sni_encrypt_port_offset,
        sni_ip_key_count = snapshot.sni_ip_keys.len(),
        sni_ips = ?sni_ips,
        pre_acc_domain_count = snapshot.pre_acc_domains.len(),
        pre_acc_domains = ?snapshot.pre_acc_domains,
        pre_acc_extra = ?snapshot.pre_acc_extra,
        pre_acc_extra_present = snapshot.pre_acc_extra.is_some(),
        is_bound = ?snapshot.is_bound,
        body_len,
        "Received BoundUser"
    );
}

fn device_mac_error(expected_mac: &str, device_mac: Option<&str>) -> Option<String> {
    let device_mac = match device_mac {
        Some(value) => value,
        None => return Some("Acc/StopAcc has no device MAC".to_string()),
    };
    let device_mac = match normalize_mac(device_mac) {
        Ok(value) => value,
        Err(_) => return Some(format!("invalid device MAC {device_mac}")),
    };
    (device_mac != expected_mac).then(|| {
        format!(
            "device MAC {device_mac} does not match our device {}",
            expected_mac
        )
    })
}

#[cfg(test)]
mod tests {
    use super::device_mac_error;

    #[test]
    fn device_mac_guard_rejects_missing_invalid_and_foreign_devices() {
        let expected_mac = "02:11:22:33:44:55";

        assert!(device_mac_error(expected_mac, None).is_some());
        assert!(device_mac_error(expected_mac, Some("invalid")).is_some());
        assert!(device_mac_error(expected_mac, Some("aa:bb:cc:dd:ee:ff")).is_some());
    }

    #[test]
    fn device_mac_guard_accepts_the_same_mac_with_different_case() {
        assert_eq!(
            device_mac_error("aa:bb:0c:dd:ee:ff", Some("AA:bB:0c:DD:eE:fF")),
            None
        );
    }
}
