use super::ids::allocate_cid_value;
use super::{BridgeId, UdpRuntimeManager};
use std::collections::HashSet;
use tokio_util::sync::CancellationToken;

#[test]
fn cid_prefers_source_port_before_falling_back_to_scan_range() {
    let mut used = HashSet::new();
    assert_eq!(
        allocate_cid_value(400, |value| used.contains(&value)),
        Some(400)
    );
    used.insert(400);
    assert_eq!(
        allocate_cid_value(400, |value| used.contains(&value)),
        Some(0x401)
    );
}

#[test]
fn cid_scan_stops_when_the_fallback_range_is_exhausted() {
    assert_eq!(
        allocate_cid_value(u16::MAX, |_| true),
        None,
        "an occupied source port must not wrap into an invalid CID"
    );
}

#[tokio::test]
async fn manager_allocates_unique_ids_under_concurrent_associations() {
    let manager = UdpRuntimeManager::new(CancellationToken::new());
    let mut tasks = tokio::task::JoinSet::new();
    for _ in 0..32 {
        let manager = manager.clone();
        tasks.spawn(async move { manager.allocate_cid(400).await.unwrap().get() });
    }

    let mut allocated = HashSet::new();
    while let Some(result) = tasks.join_next().await {
        assert!(allocated.insert(result.unwrap()), "duplicate CID allocated");
    }
    assert_eq!(allocated.len(), 32);
}

#[tokio::test]
async fn rebinding_a_channel_keeps_cleanup_owned_by_its_current_bridge() {
    let manager = UdpRuntimeManager::new(CancellationToken::new());
    let cid = manager.allocate_cid(400).await.unwrap();
    let old_bridge = manager.allocate_bridge().await.unwrap();
    let current_bridge = manager.allocate_bridge().await.unwrap();

    manager.bind_channel(cid, old_bridge).await.unwrap();
    manager.bind_channel(cid, current_bridge).await.unwrap();
    manager.remove_bridge(old_bridge).await;

    assert_ne!(manager.allocate_cid(400).await.unwrap(), cid);
    manager.remove_bridge(current_bridge).await;
    assert_eq!(manager.allocate_cid(400).await.unwrap(), cid);
}

#[tokio::test]
async fn manager_rejects_unregistered_channels_and_stops_allocating_after_close() {
    let manager = UdpRuntimeManager::new(CancellationToken::new());
    let cid = manager.allocate_cid(400).await.unwrap();
    let bridge = manager.allocate_bridge().await.unwrap();
    let missing_cid = super::UdpCid::new(401);
    let missing_bridge = BridgeId::new(401);

    assert!(manager.bind_channel(missing_cid, bridge).await.is_err());
    assert!(manager.bind_channel(cid, missing_bridge).await.is_err());
    manager.close();
    assert!(manager.allocate_cid(400).await.is_none());
    assert!(manager.allocate_bridge().await.is_none());
}

#[tokio::test]
async fn session_cancellation_disables_manager_operations_too() {
    let session_cancel = CancellationToken::new();
    let manager = UdpRuntimeManager::new(session_cancel.clone());
    session_cancel.cancel();

    assert!(manager.is_cancelled());
    assert!(manager.allocate_cid(400).await.is_none());
    assert!(manager.allocate_bridge().await.is_none());
}
