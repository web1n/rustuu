mod server;
mod snapshot;
mod system_proxy;

use std::path::Path;

/// Runs the engine server in the current process and serves requests over a Unix socket.
pub fn run_engine_server(socket_path: &Path) -> Result<(), String> {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .map_err(|error| format!("failed to create engine runtime: {error}"))?;
    let result = runtime.block_on(server::serve(socket_path));
    let shutdown_started = std::time::Instant::now();
    drop(runtime);
    tracing::info!(
        elapsed_ms = shutdown_started.elapsed().as_millis() as u64,
        "Engine Tokio runtime stopped"
    );
    result
}
