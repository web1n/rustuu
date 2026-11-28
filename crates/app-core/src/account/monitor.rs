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
                            tracing::warn!(error = %error, "Periodic account session check failed");
                        }
                    }
                }
            }
        }
    }
}
