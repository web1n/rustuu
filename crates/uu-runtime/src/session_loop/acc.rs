use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Instant;

use tokio::time::timeout;
use uu_channel::{build_tunneled_resolver_with_transport, TunnelDnsTransport};
use uu_control::{AccSnapshot, ControlConnection, ControlError};
use uu_mainlink::MainlinkClient;

use crate::backend::LiveState;
use crate::policy::DomainPolicy;
use crate::session::open_acc_sessions;
use crate::session::{
    invalidate_udp_runtime, ACC_NODE_TIMEOUT, ACC_REPLY_TIMEOUT, MAX_NODE_ATTEMPTS,
};
use crate::udp_runtime::{UdpRuntimeManager, UdpRuntimeSlot};

pub(super) async fn handle_acc_update(
    control: &mut ControlConnection,
    task_state: &LiveState,
    mainlinks: &mut Vec<MainlinkClient>,
    snapshot: Arc<AccSnapshot>,
) -> Result<(), ControlError> {
    let started_at = Instant::now();
    tracing::debug!(
        game = ?snapshot.game,
        zone = ?snapshot.zone,
        "Switching live Acc session"
    );
    invalidate_udp_runtime(task_state).await;
    mainlinks.clear();
    task_state.begin_acceleration(snapshot.game.clone(), snapshot.zone.clone());
    task_state.updates.send_replace(());

    let result = timeout(
        ACC_REPLY_TIMEOUT,
        open_acc_sessions(&snapshot, MAX_NODE_ATTEMPTS, ACC_NODE_TIMEOUT),
    )
    .await;
    let (clients, configs, acc_result) = match result {
        Ok((clients, configs)) if !configs.is_empty() => (clients, configs, 0),
        Ok(_) => {
            tracing::warn!("No Acc node could establish a mainlink session");
            (Vec::new(), Vec::new(), 1)
        }
        Err(_) => {
            tracing::warn!(
                timeout_seconds = ACC_REPLY_TIMEOUT.as_secs(),
                "Acc mainlink setup timed out"
            );
            (Vec::new(), Vec::new(), 1)
        }
    };

    control.send_acc_reply(&snapshot, acc_result).await?;
    control.set_device_online(acc_result == 0).await?;

    if acc_result == 0 {
        let tunnel_dns_transport = TunnelDnsTransport::from_env();
        let tunneled_resolver =
            match build_tunneled_resolver_with_transport(configs.clone(), tunnel_dns_transport) {
                Ok(resolver) => Some(resolver),
                Err(error) => {
                    tracing::warn!(
                        error = %error,
                        ?tunnel_dns_transport,
                        "Failed to build UU tunneled DNS resolver"
                    );
                    None
                }
            };
        let generation = task_state.udp_generation.load(Ordering::Acquire);
        let udp_manager = UdpRuntimeManager::new(task_state.session_cancel.clone());
        *task_state.udp_runtime.write().await = Some(UdpRuntimeSlot {
            generation,
            manager: udp_manager,
        });
        tracing::debug!(generation, "Prepared UDP runtime slot");
        task_state.activate_acceleration(
            configs,
            tunneled_resolver,
            DomainPolicy::from_snapshot(&snapshot, control.bound_user()),
            snapshot.game.clone(),
            snapshot.zone.clone(),
        );
        *mainlinks = clients;
        tracing::info!(
            nodes = mainlinks.len(),
            game = ?snapshot.game,
            zone = ?snapshot.zone,
            elapsed_ms = started_at.elapsed().as_millis() as u64,
            "Acceleration started"
        );
    } else {
        task_state.clear_acceleration();
    }
    task_state.updates.send_replace(());
    Ok(())
}
