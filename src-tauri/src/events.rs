use std::sync::Arc;

use rustuu_app_core::{AppCore, AppEvent};
use tauri::Emitter;

pub(crate) fn start(state: Arc<AppCore>, app: tauri::AppHandle) {
    tauri::async_runtime::spawn(async move {
        let events = state.subscribe();
        forward_events(events, move |event| {
            match event {
                AppEvent::TunFailed(message) => {
                    let _ = app.emit("tun-failed", message);
                }
                AppEvent::ProxyFailed(message) => {
                    let _ = app.emit("system-proxy-failed", message);
                }
                AppEvent::StatusChanged => {}
            }
            let _ = app.emit("status-changed", ());
        })
        .await;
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
