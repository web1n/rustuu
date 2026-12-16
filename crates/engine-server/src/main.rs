use std::path::PathBuf;
use std::process::ExitCode;

use clap::Parser;
use rustuu_logging::{initialize_global_log_store, LogCaptureLayer, LogSource};
use tracing_subscriber::prelude::*;
use tracing_subscriber::EnvFilter;

#[derive(Debug, Parser)]
#[command(name = "rustuu-engine", about = "RustUU accelerator engine")]
struct Args {
    /// Parent-created Unix socket used for engine IPC.
    #[arg(long, hide = true)]
    engine_socket: PathBuf,
    /// Enable debug logging.
    #[arg(long)]
    debug: bool,
}

fn main() -> ExitCode {
    let args = Args::parse();
    let filter = if args.debug {
        EnvFilter::new("debug")
    } else {
        EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info"))
    };
    let logs = initialize_global_log_store(LogSource::Engine);
    let subscriber = tracing_subscriber::registry()
        .with(filter)
        .with(tracing_subscriber::fmt::layer().with_writer(std::io::stderr))
        .with(LogCaptureLayer::new(logs));
    let _ = tracing::subscriber::set_global_default(subscriber);

    match rustuu_engine::run_engine_server(&args.engine_socket) {
        Ok(()) => {
            tracing::info!("Engine subprocess exiting");
            ExitCode::SUCCESS
        }
        Err(error) => {
            tracing::error!(error = %error, "Engine server failed");
            ExitCode::FAILURE
        }
    }
}
