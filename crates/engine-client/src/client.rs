use std::future::Future;
use std::path::Path;
use std::process::Stdio;
use std::sync::Arc;
use std::time::{Duration, Instant};

use remoc::{rch, Cfg, Connect, ConnectExt};
use tokio::net::UnixListener;
use tokio::process::{Child, Command};
use tokio::sync::{watch, Mutex};
use tokio::time::timeout;
use uu_control::ControlConfig;

use crate::api::{EngineApi, EngineApiClient, EngineError, EngineStatus, EngineUpdate};
use crate::EngineOptions;
use rustuu_logging::LogRecord;

const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
const REQUEST_TIMEOUT: Duration = Duration::from_secs(30);
const SHUTDOWN_TIMEOUT: Duration = Duration::from_secs(10);

pub(crate) struct EngineClient {
    child: Mutex<Child>,
    api: Mutex<Option<EngineApiClient>>,
    _socket_dir: tempfile::TempDir,
}

impl EngineClient {
    pub async fn spawn(
        executable: &Path,
        config: Option<&ControlConfig>,
        options: EngineOptions,
        mixed_proxy_port: u16,
        debug: bool,
        mut stop_requested: watch::Receiver<bool>,
    ) -> Result<
        (
            Arc<Self>,
            rch::broadcast::Receiver<EngineUpdate>,
            Vec<LogRecord>,
            rch::broadcast::Receiver<LogRecord>,
            EngineStatus,
        ),
        String,
    > {
        tracing::info!(executable = %executable.display(), "Starting engine subprocess");
        let socket_dir = tempfile::Builder::new()
            .prefix("ru-")
            .tempdir()
            .map_err(|error| format!("failed to create engine IPC directory: {error}"))?;
        let socket_path = socket_dir.path().join("ipc");
        let listener = UnixListener::bind(&socket_path)
            .map_err(|error| format!("failed to bind engine IPC socket: {error}"))?;
        let mut command = Command::new(executable);
        command.arg("--engine-socket").arg(&socket_path);
        if debug {
            command.arg("--debug");
        }
        let child = command
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::inherit())
            .kill_on_drop(true)
            .spawn()
            .map_err(|error| {
                tracing::error!(%error, "Failed to start engine subprocess");
                format!("failed to start engine process: {error}")
            })?;
        let process_id = child.id();
        let client = Arc::new(Self {
            child: Mutex::new(child),
            api: Mutex::new(None),
            _socket_dir: socket_dir,
        });

        if *stop_requested.borrow() {
            client.terminate().await;
            return Err("engine startup cancelled".to_string());
        }

        let setup: Result<_, String> = tokio::select! {
            setup = async {
                let api: EngineApiClient = match timeout(CONNECT_TIMEOUT, async {
                    let (stream, _) = listener
                        .accept()
                        .await
                        .map_err(|error| format!("failed to accept engine IPC socket: {error}"))?;
                    let (reader, writer) = stream.into_split();
                    Connect::io(Cfg::default(), reader, writer)
                        .consume()
                        .await
                        .map_err(|error| format!("failed to connect to engine IPC: {error}"))
                })
                .await
                {
                    Ok(Ok(api)) => api,
                    Ok(Err(error)) => return Err(error),
                    Err(_) => return Err("engine IPC connection timed out".to_string()),
                };
                *client.api.lock().await = Some(api.clone());

                let (log_snapshot, logs) = call("subscribe_logs", api.subscribe_logs()).await?;
                let updates = call("subscribe", api.subscribe()).await?;
                let status = call(
                    "initialize",
                    api.initialize(config.cloned(), options, mixed_proxy_port),
                )
                .await?;
                Ok::<_, String>((updates, log_snapshot, logs, status))
            } => setup,
            _ = stop_requested.changed() => Err("engine startup cancelled".to_string()),
        };
        let (updates_rx, log_snapshot, logs_rx, status) = match setup {
            Ok(result) => result,
            Err(error) => {
                client.terminate().await;
                return Err(error);
            }
        };

        tracing::info!(process_id = ?process_id, "Engine subprocess initialized");
        Ok((client, updates_rx, log_snapshot, logs_rx, status))
    }

    pub async fn snapshot(&self) -> Result<EngineStatus, String> {
        call("snapshot", self.api().await?.snapshot()).await
    }

    pub async fn request_bound_check(&self) -> Result<(), String> {
        call(
            "request_bound_check",
            self.api().await?.request_bound_check(),
        )
        .await
    }

    pub async fn reconnect(&self) -> Result<(), String> {
        call("reconnect", self.api().await?.reconnect()).await
    }

    pub async fn shutdown(&self) {
        // Dropping the remote API closes the Remoc request channel. The server
        // then returns from `serve()` and stops the accelerator before exiting.
        drop(self.api.lock().await.take());
    }

    pub async fn terminate(&self) {
        drop(self.api.lock().await.take());
        let mut child = self.child.lock().await;
        let process_id = child.id();
        let _ = child.kill().await;
        let status = child.wait().await;
        tracing::warn!(process_id = ?process_id, ?status, "Terminated engine subprocess");
    }

    async fn api(&self) -> Result<EngineApiClient, String> {
        self.api
            .lock()
            .await
            .clone()
            .ok_or_else(|| "engine IPC connection is closed".to_string())
    }

    pub async fn wait_for_exit(&self) {
        let mut child = self.child.lock().await;
        match timeout(SHUTDOWN_TIMEOUT, child.wait()).await {
            Ok(Ok(status)) => tracing::info!(?status, "Engine subprocess exited"),
            Ok(Err(error)) => tracing::warn!(%error, "Failed while waiting for engine subprocess"),
            Err(_) => {
                tracing::warn!("Engine subprocess did not exit in time; killing it");
                let _ = child.kill().await;
                let _ = child.wait().await;
            }
        }
    }
}

async fn call<T>(
    name: &'static str,
    future: impl Future<Output = Result<T, EngineError>>,
) -> Result<T, String> {
    let started_at = Instant::now();
    if name == "snapshot" {
        tracing::trace!(method = name, "Calling engine IPC method");
    } else {
        tracing::debug!(method = name, "Calling engine IPC method");
    }
    let result = timeout(REQUEST_TIMEOUT, future).await;
    match result {
        Ok(Ok(value)) => {
            if name == "snapshot" {
                tracing::trace!(
                    method = name,
                    elapsed_ms = elapsed_ms(started_at),
                    "Engine IPC call completed"
                );
            } else {
                tracing::debug!(
                    method = name,
                    elapsed_ms = elapsed_ms(started_at),
                    "Engine IPC call completed"
                );
            }
            Ok(value)
        }
        Ok(Err(error)) => {
            tracing::warn!(method = name, elapsed_ms = elapsed_ms(started_at), %error, "Engine IPC call failed");
            Err(error.to_string())
        }
        Err(_) => {
            let message = "engine request timed out".to_string();
            tracing::warn!(method = name, elapsed_ms = elapsed_ms(started_at), %message, "Engine IPC call timed out");
            Err(message)
        }
    }
}

fn elapsed_ms(started_at: Instant) -> u64 {
    started_at.elapsed().as_millis().min(u128::from(u64::MAX)) as u64
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicBool, Ordering};

    struct DropFlag(Arc<AtomicBool>);

    impl Drop for DropFlag {
        fn drop(&mut self) {
            self.0.store(true, Ordering::Release);
        }
    }

    #[tokio::test(start_paused = true)]
    async fn request_timeout_drops_pending_ipc_future() {
        let dropped = Arc::new(AtomicBool::new(false));
        let guard = DropFlag(dropped.clone());
        let error = call("reconnect", async move {
            let _guard = guard;
            std::future::pending::<Result<(), EngineError>>().await
        })
        .await
        .expect_err("pending IPC requests must time out");

        assert_eq!(error, "engine request timed out");
        assert!(dropped.load(Ordering::Acquire));
    }

    #[tokio::test]
    async fn remote_request_error_is_returned_to_the_controller() {
        let error = call::<()>("reconnect", async {
            Err(EngineError::Message("engine is unavailable".into()))
        })
        .await
        .expect_err("remote errors must remain visible to the controller");

        assert_eq!(error, "engine is unavailable");
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn terminate_kills_and_reaps_child_process() {
        let child = Command::new("sleep").arg("30").spawn().unwrap();
        let client = EngineClient {
            child: Mutex::new(child),
            api: Mutex::new(None),
            _socket_dir: tempfile::tempdir().unwrap(),
        };

        client.terminate().await;

        let mut child = client.child.lock().await;
        assert!(child.try_wait().unwrap().is_some());
    }

    #[cfg(unix)]
    #[tokio::test(start_paused = true)]
    async fn wait_for_exit_kills_a_child_that_exceeds_the_grace_period() {
        let child = Command::new("sleep").arg("30").spawn().unwrap();
        let client = EngineClient {
            child: Mutex::new(child),
            api: Mutex::new(None),
            _socket_dir: tempfile::tempdir().unwrap(),
        };

        client.wait_for_exit().await;

        let mut child = client.child.lock().await;
        assert!(child.try_wait().unwrap().is_some());
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn wait_for_exit_allows_a_child_to_finish_gracefully() {
        let child = Command::new("sleep").arg("1").spawn().unwrap();
        let client = EngineClient {
            child: Mutex::new(child),
            api: Mutex::new(None),
            _socket_dir: tempfile::tempdir().unwrap(),
        };

        client.wait_for_exit().await;

        let mut child = client.child.lock().await;
        assert!(child.try_wait().unwrap().unwrap().success());
    }
}
