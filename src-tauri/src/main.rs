#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod commands;

use clap::Parser;
use rustuu_app_core::{default_config_path, AppCore};
use tauri::Manager;
use tracing_subscriber::EnvFilter;

#[derive(Debug, Parser)]
#[command(name = "rustuu", version, about = "RustUU accelerator")]
struct CommandLineArgs {
    /// Enable debug logging.
    #[arg(long)]
    debug: bool,
}

fn parse_args(args: impl IntoIterator<Item = String>) -> Result<CommandLineArgs, String> {
    CommandLineArgs::try_parse_from(std::iter::once("rustuu".to_string()).chain(args))
        .map_err(|error| error.to_string())
}

fn main() {
    let args = match parse_args(std::env::args().skip(1)) {
        Ok(args) => args,
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(2);
        }
    };
    let filter = if args.debug {
        EnvFilter::new("debug")
    } else {
        EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info"))
    };
    let _ = tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_writer(std::io::stderr)
        .try_init();
    let app = tauri::Builder::default()
        .runtime(tauri_runtime_wry::Wry::default())
        .setup(move |app| {
            let engine_executable = app
                .path()
                .resolve("rustuu-engine", tauri::path::BaseDirectory::Resource)
                .ok();
            let state =
                AppCore::load_with_engine(default_config_path(), engine_executable, args.debug);
            app.manage(state.clone());
            // AppCore::start schedules Tokio tasks; Tauri setup itself has no Tokio context.
            tauri::async_runtime::spawn(async move { state.start() });

            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::status::get_status,
        ])
        .build(tauri::generate_context!())
        .unwrap_or_else(|error| {
            eprintln!("error while building rustuu: {error}");
            std::process::exit(1);
        });
    app.run(|app, event| match event {
        _ => {}
    });
}
