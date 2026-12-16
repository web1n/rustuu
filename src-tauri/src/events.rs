use std::sync::Arc;

use rustuu_app_core::{AppCore, AppEvent};
use rustuu_logging::{LogRecord, LogStore};
use tauri::Emitter;
use tokio::time::{interval, Duration, MissedTickBehavior};

pub(crate) fn start(state: Arc<AppCore>, app: tauri::AppHandle) {
    tauri::async_runtime::spawn(async move {
        let events = state.subscribe();
        forward_events(events, move |event| match event {
            AppEvent::StatusChanged => {
                let _ = app.emit("status-changed", ());
            }
            AppEvent::Notification(notification) => {
                let _ = app.emit("app-notification", notification);
            }
        })
        .await;
    });
}

pub(crate) fn start_log_events(logs: Arc<LogStore>, app: tauri::AppHandle) {
    tauri::async_runtime::spawn(async move {
        let mut updates = logs.subscribe();
        let mut timer = interval(Duration::from_millis(120));
        timer.set_missed_tick_behavior(MissedTickBehavior::Delay);
        let mut pending = Vec::<LogRecord>::new();
        loop {
            tokio::select! {
                record = updates.recv() => match record {
                    Ok(record) => pending.push(record),
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {
                        pending.extend(logs.snapshot(rustuu_logging::LOG_CAPACITY));
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                },
                _ = timer.tick() => {
                    if !pending.is_empty() {
                        let batch = std::mem::take(&mut pending);
                        let _ = app.emit("logs-appended", batch);
                    }
                }
            }
        }
    });
}

async fn forward_events(
    mut events: tokio::sync::broadcast::Receiver<AppEvent>,
    mut emit: impl FnMut(AppEvent) + Send + 'static,
) {
    loop {
        match events.recv().await {
            Ok(event) => emit(event),
            Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
            Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::sync::mpsc;
    use tokio::time::{timeout, Duration};

    #[tokio::test]
    async fn forwards_status_and_accelerator_events_then_exits_on_close() {
        let (events, receiver) = tokio::sync::broadcast::channel(4);
        let (emitted, mut output) = mpsc::unbounded_channel();
        let task = tokio::spawn(forward_events(receiver, move |event| {
            let _ = emitted.send(event);
        }));

        events.send(AppEvent::StatusChanged).unwrap();
        events.send(AppEvent::StatusChanged).unwrap();
        drop(events);

        timeout(Duration::from_secs(1), task)
            .await
            .expect("bridge should stop when the event channel closes")
            .expect("bridge task should finish cleanly");
        assert!(output.try_recv().is_ok());
        assert!(matches!(output.try_recv(), Ok(AppEvent::StatusChanged)));
        assert!(output.try_recv().is_err());
    }

    #[tokio::test]
    async fn lagged_event_receiver_continues_with_the_latest_event() {
        let (events, receiver) = tokio::sync::broadcast::channel(1);
        let (emitted, mut output) = mpsc::unbounded_channel();
        events.send(AppEvent::StatusChanged).unwrap();
        events.send(AppEvent::StatusChanged).unwrap();
        let task = tokio::spawn(forward_events(receiver, move |event| {
            let _ = emitted.send(event);
        }));
        drop(events);

        timeout(Duration::from_secs(1), task)
            .await
            .expect("lagged bridge should continue and then observe channel close")
            .expect("bridge task should finish cleanly");
        assert!(output.try_recv().is_ok());
        assert!(output.try_recv().is_err());
    }

    #[tokio::test]
    async fn forwards_notifications_with_the_diagnostic_message() {
        let (events, receiver) = tokio::sync::broadcast::channel(4);
        let (emitted, mut output) = mpsc::unbounded_channel();
        let task = tokio::spawn(forward_events(receiver, move |event| {
            let _ = emitted.send(event);
        }));

        events
            .send(AppEvent::Notification(rustuu_app_core::AppNotification {
                kind: rustuu_app_core::AppNotificationKind::Warning,
                message: "route cleanup failed".into(),
            }))
            .unwrap();
        drop(events);

        timeout(Duration::from_secs(1), task)
            .await
            .unwrap()
            .unwrap();
        assert!(matches!(
            output.try_recv(),
            Ok(AppEvent::Notification(notification))
                if notification.message == "route cleanup failed"
        ));
        assert!(output.try_recv().is_err());
    }
}
