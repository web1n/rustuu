use std::sync::Arc;

use tokio::task::JoinHandle;
use tokio::time::{interval_at, Duration, Instant, MissedTickBehavior};
use tokio_util::sync::CancellationToken;

use crate::state::AppCore;

const ACCOUNT_SESSION_CHECK_INTERVAL: Duration = Duration::from_secs(60);

pub(crate) fn start_session_monitor(
    app: &Arc<AppCore>,
    cancel: CancellationToken,
) -> JoinHandle<()> {
    let app = Arc::clone(app);
    tokio::spawn(run_session_monitor(app, cancel))
}

async fn run_session_monitor(app: Arc<AppCore>, cancel: CancellationToken) {
    let mut timer = interval_at(
        Instant::now() + ACCOUNT_SESSION_CHECK_INTERVAL,
        ACCOUNT_SESSION_CHECK_INTERVAL,
    );
    timer.set_missed_tick_behavior(MissedTickBehavior::Delay);
    loop {
        tokio::select! {
            _ = cancel.cancelled() => break,
            _ = timer.tick() => {
                let check = async {
                    if !app.has_router_session().await {
                        return Ok(());
                    }
                    let refresh_account_data = app.account_data_needs_refresh().await;
                    app.check_account_session_for_monitor(refresh_account_data).await
                };
                tokio::select! {
                    biased;
                    _ = cancel.cancelled() => break,
                    result = check => {
                        if let Err(error) = result {
                            tracing::warn!(
                                error = %error,
                                "Periodic account session check failed"
                            );
                        }
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::run_session_monitor;
    use crate::state::AppCore;
    use std::time::{Duration, SystemTime, UNIX_EPOCH};
    use tokio::time::timeout;
    use tokio_util::sync::CancellationToken;

    fn config_path() -> std::path::PathBuf {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        std::env::temp_dir()
            .join(format!("rustuu-monitor-{}-{nonce}", std::process::id()))
            .join("config.json")
    }

    #[tokio::test(start_paused = true)]
    async fn account_session_monitor_stops_when_cancelled_before_first_tick() {
        let path = config_path();
        let app = AppCore::load(path.clone());
        let cancel = CancellationToken::new();
        let task = tokio::spawn(run_session_monitor(app.clone(), cancel.clone()));

        cancel.cancel();

        timeout(Duration::from_millis(250), task)
            .await
            .expect("monitor should observe cancellation without waiting for its first tick")
            .expect("monitor task should exit cleanly");
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    #[tokio::test(start_paused = true)]
    async fn account_session_monitor_cancels_an_in_flight_check() {
        let path = config_path();
        let app = AppCore::load(path.clone());
        let control = app.control.lock().await;
        let cancel = CancellationToken::new();
        let task = tokio::spawn(run_session_monitor(app.clone(), cancel.clone()));

        tokio::task::yield_now().await;
        tokio::time::advance(super::ACCOUNT_SESSION_CHECK_INTERVAL).await;
        tokio::task::yield_now().await;
        cancel.cancel();

        timeout(Duration::from_millis(250), task)
            .await
            .expect("monitor should cancel a check waiting on the control client")
            .expect("monitor task should exit cleanly");
        drop(control);
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }
}
