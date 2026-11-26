mod acc;

use self::acc::handle_acc_update;
use std::sync::atomic::Ordering;

use tokio::sync::mpsc;
use tokio::time::{interval, interval_at, timeout, Duration, Instant, MissedTickBehavior};

use uu_control::{ControlConnection, ControlEvent};
use uu_mainlink::MainlinkClient;

use crate::backend::LiveState;
use crate::policy::DomainPolicy;

use crate::session::{
    invalidate_udp_runtime, StopAccelerationReply, DEVICE_LIST_INITIAL_DELAY, DEVICE_LIST_INTERVAL,
    ECHO_INTERVAL, ECHO_REPLY_TIMEOUT, MAINLINK_KEEPALIVE_INTERVAL,
};

pub(crate) async fn run_session(
    mut control: ControlConnection,
    task_state: LiveState,
    mut bound_check_rx: mpsc::Receiver<()>,
    mut stop_acceleration_rx: mpsc::Receiver<StopAccelerationReply>,
) {
    let mut mainlinks: Vec<MainlinkClient> = Vec::new();
    let mut heartbeat = interval(ECHO_INTERVAL);
    let mut mainlink_keepalive = interval(MAINLINK_KEEPALIVE_INTERVAL);
    let mut device_list = interval_at(
        Instant::now() + DEVICE_LIST_INITIAL_DELAY,
        DEVICE_LIST_INTERVAL,
    );
    heartbeat.set_missed_tick_behavior(MissedTickBehavior::Delay);
    mainlink_keepalive.set_missed_tick_behavior(MissedTickBehavior::Skip);
    device_list.set_missed_tick_behavior(MissedTickBehavior::Delay);
    let mut echo_deadline = Box::pin(tokio::time::sleep(ECHO_REPLY_TIMEOUT));
    let mut echo_waiting = false;
    let mut echo_attempts = 0u8;
    loop {
        tokio::select! {
            _ = task_state.session_cancel.cancelled() => {
                match timeout(Duration::from_secs(1), control.set_device_online(false)).await {
                    Ok(Ok(())) => {}
                    Ok(Err(error)) => {
                        tracing::debug!(%error, "Failed to send offline device state during shutdown");
                    }
                    Err(error) => {
                        tracing::debug!(%error, "Timed out sending offline device state during shutdown");
                    }
                }
                break;
            }
            bound_check = bound_check_rx.recv() => {
                let Some(()) = bound_check else {
                    break;
                };
                if let Err(error) = control.request_bound_check().await {
                    tracing::warn!(error = %error, "Bound state refresh request failed");
                }
            }
            stop_request = stop_acceleration_rx.recv() => {
                let Some(reply) = stop_request else {
                    break;
                };
                clear_live_acceleration(&task_state, &mut mainlinks).await;
                match control.set_device_online(false).await {
                    Ok(()) => {
                        task_state.updates.send_replace(());
                        tracing::debug!("Live Acc session stopped");
                        let _ = reply.send(Ok(()));
                    }
                    Err(error) => {
                        let message = error.to_string();
                        let _ = reply.send(Err(message));
                        tracing::warn!(error = %error, "Failed to send DeviceList after stopping Acc");
                        break;
                    }
                }
            }
            _ = heartbeat.tick() => {
                if echo_waiting {
                    continue;
                }
                if let Err(error) = control.send_echo().await {
                    tracing::warn!(error = %error, "Control echo failed");
                    break;
                }
                echo_attempts = 1;
                echo_waiting = true;
                echo_deadline.as_mut().reset(Instant::now() + ECHO_REPLY_TIMEOUT);
            }
            _ = mainlink_keepalive.tick(), if !mainlinks.is_empty() => {
                for (index, mainlink) in mainlinks.iter_mut().enumerate() {
                    if let Err(error) = mainlink.send_keepalive().await {
                        tracing::warn!(index, error = %error, "Acc mainlink keepalive failed");
                        break;
                    }
                    tracing::debug!(index, "Acc mainlink keepalive sent");
                }
            }
            _ = &mut echo_deadline, if echo_waiting => {
                if echo_attempts >= 3 {
                    tracing::warn!("Control echo missed three replies");
                    break;
                }
                if let Err(error) = control.send_echo().await {
                    tracing::warn!(error = %error, "Control echo retry failed");
                    break;
                }
                echo_attempts += 1;
                echo_deadline.as_mut().reset(Instant::now() + ECHO_REPLY_TIMEOUT);
            }
            _ = device_list.tick() => {
                if let Err(error) = control.send_device_list().await {
                    tracing::warn!(error = %error, "Device list refresh failed");
                    break;
                }
                tracing::debug!("Device list refreshed");
            }
            result = control.next_event() => {
                match result {
                    Ok(ControlEvent::AccUpdated(snapshot)) => {
                        if let Err(error) =
                            handle_acc_update(&mut control, &task_state, &mut mainlinks, snapshot)
                                .await
                        {
                            tracing::warn!(error = %error, "Acc update handling failed");
                            break;
                        }
                    }
                    Ok(ControlEvent::BoundUserUpdated(snapshot)) => {
                        if let Some(acc) = control.current_acc() {
                            task_state.update_routing_policy(DomainPolicy::from_snapshot(
                                acc,
                                Some(snapshot.as_ref()),
                            ));
                        }
                        task_state.updates.send_replace(());
                    }
                    Ok(ControlEvent::StopAcc) => {
                        clear_live_acceleration(&task_state, &mut mainlinks).await;
                        if let Err(error) = control.set_device_online(false).await {
                            tracing::warn!(error = %error, "Failed to clear DeviceList acceleration state");
                            break;
                        }
                        task_state.updates.send_replace(());
                        tracing::debug!("live Acc session cleared");
                    }
                    Ok(ControlEvent::BoundChanged(bound)) => {
                        *task_state.bound.write().await = Some(bound);
                        task_state.updates.send_replace(());
                    }
                    Ok(ControlEvent::EchoReply) => {
                        echo_waiting = false;
                        echo_attempts = 0;
                    }
                    Ok(ControlEvent::Unknown(_)) => {}
                    Err(error) => {
                        tracing::warn!(error = %error, "Control session stopped");
                        break;
                    }
                }
            }
        }
    }
    task_state.connected.store(false, Ordering::Release);
    clear_live_acceleration(&task_state, &mut mainlinks).await;
    task_state.updates.send_replace(());
}

async fn clear_live_acceleration(task_state: &LiveState, mainlinks: &mut Vec<MainlinkClient>) {
    invalidate_udp_runtime(task_state).await;
    mainlinks.clear();
    task_state.clear_acceleration();
}
