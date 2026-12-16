#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod commands;
mod events;
mod tray;

use clap::Parser;
use rustuu_app_core::{default_config_path, AppCore};
use rustuu_logging::{initialize_global_log_store, LogCaptureLayer, LogSource};
use tauri::Manager;
use tracing_subscriber::prelude::*;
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
    let logs = initialize_global_log_store(LogSource::Desktop);
    let subscriber = tracing_subscriber::registry()
        .with(filter)
        .with(tracing_subscriber::fmt::layer().with_writer(std::io::stderr))
        .with(LogCaptureLayer::new(logs.clone()));
    let _ = tracing::subscriber::set_global_default(subscriber);
    let app = tauri::Builder::default()
        .runtime(tauri_runtime_wry::Wry::default())
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            tray::show_main_window(app);
        }))
        .on_window_event(tray::handle_window_event)
        .setup(move |app| {
            let logs = logs.clone();
            #[cfg(debug_assertions)]
            let engine_executable = std::env::current_exe().ok().map(|executable| {
                executable.with_file_name(format!("rustuu-engine{}", std::env::consts::EXE_SUFFIX))
            });
            #[cfg(not(debug_assertions))]
            let engine_executable = app
                .path()
                .resolve(
                    "resources/rustuu-engine",
                    tauri::path::BaseDirectory::Resource,
                )
                .ok();
            let state =
                AppCore::load_with_engine(default_config_path(), engine_executable, args.debug);
            app.manage(state.clone());
            app.manage(logs.clone());
            tray::setup(app)?;
            events::start(state.clone(), app.handle().clone());
            events::start_log_events(logs, app.handle().clone());
            // AppCore::start schedules Tokio tasks; Tauri setup itself has no Tokio context.
            tauri::async_runtime::spawn(async move { state.start() });

            let state = app.state::<std::sync::Arc<AppCore>>().inner().clone();
            let app_handle = app.handle().clone();
            tauri::async_runtime::spawn(async move {
                match tokio::signal::ctrl_c().await {
                    Ok(()) => {
                        tracing::info!("Received Ctrl+C, shutting down RustUU");
                        state.shutdown().await;
                        app_handle.exit(130);
                    }
                    Err(error) => tracing::error!(%error, "Failed to listen for Ctrl+C"),
                }
            });
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::status::get_status,
            commands::status::check_account_session,
            commands::catalog::get_game_catalog,
            commands::status::reconnect,
            commands::logs::get_recent_logs,
            commands::about::get_app_version,
            commands::about::consume_about_open_request,
            commands::settings::get_app_setting_definitions,
            commands::settings::get_app_setting,
            commands::settings::update_app_setting,
            commands::settings::consume_settings_open_request,
            commands::acceleration::start_acceleration,
            commands::acceleration::stop_acceleration,
            commands::account::request_verification_code,
            commands::account::login_and_bind,
            commands::account::unbind
        ])
        .build(tauri::generate_context!())
        .unwrap_or_else(|error| {
            tracing::error!(error = %error, "Error while building rustuu");
            std::process::exit(1);
        });
    app.run(|app, event| match event {
        #[cfg(target_os = "macos")]
        tauri::RunEvent::Reopen {
            has_visible_windows: false,
            ..
        } => tray::show_main_window(app),
        tauri::RunEvent::ExitRequested { api, code, .. } => {
            if code.is_none() {
                api.prevent_exit();
            } else if let Some(state) = app.try_state::<std::sync::Arc<AppCore>>() {
                tauri::async_runtime::block_on(state.shutdown());
            }
        }
        _ => {}
    });
}

#[cfg(test)]
mod tests {
    use super::parse_args;

    fn args(values: &[&str]) -> Vec<String> {
        values.iter().map(|value| (*value).to_string()).collect()
    }

    #[test]
    fn parses_debug_flag() {
        let parsed = parse_args(args(&["--debug"])).unwrap();
        assert!(parsed.debug);
        for removed_setting_arg in ["--no-auto-proxy", "--no-auto-tun", "--device-type"] {
            assert!(parse_args(args(&[removed_setting_arg])).is_err());
        }
    }
}
