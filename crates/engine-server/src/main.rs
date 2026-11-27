use std::path::PathBuf;
use std::process::ExitCode;

use clap::Parser;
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
    let _ = tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_writer(std::io::stderr)
        .try_init();

    match rustuu_engine::run_engine_server(&args.engine_socket) {
        Ok(()) => {
            tracing::info!("Engine subprocess exiting");
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("engine server failed: {error}");
            ExitCode::FAILURE
        }
    }
}
