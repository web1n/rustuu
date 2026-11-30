use std::sync::atomic::{AtomicBool, Ordering};
use tauri::{Emitter, Manager, Runtime, WebviewWindowBuilder, WindowEvent};

static MAIN_WINDOW_CREATING: AtomicBool = AtomicBool::new(false);

pub(crate) fn show_main_window<R: Runtime>(app: &tauri::AppHandle<R>) {
    if let Some(window) = app.get_webview_window("main") {
        #[cfg(target_os = "macos")]
        {
            let _ = app.set_activation_policy(tauri::ActivationPolicy::Regular);
            let _ = app.set_dock_visibility(true);
        }
        let _ = window.show();
        let _ = window.set_focus();
        return;
    }

    if MAIN_WINDOW_CREATING.swap(true, Ordering::AcqRel) {
        return;
    }

    #[cfg(target_os = "macos")]
    {
        let _ = app.set_activation_policy(tauri::ActivationPolicy::Regular);
        let _ = app.set_dock_visibility(true);
    }

    let app = app.clone();
    std::thread::spawn(move || {
        let config = app
            .config()
            .app
            .windows
            .iter()
            .find(|window| window.label == "main")
            .or_else(|| app.config().app.windows.first())
            .cloned();

        let result = config
            .ok_or_else(|| tauri::Error::AssetNotFound("main window configuration".into()))
            .and_then(|config| WebviewWindowBuilder::from_config(&app, &config)?.build());

        MAIN_WINDOW_CREATING.store(false, Ordering::Release);

        match result {
            Ok(window) => {
                let _ = window.show();
                let _ = window.set_focus();
            }
            Err(error) => tracing::error!(%error, "Failed to recreate main webview window"),
        }
    });
}

pub(crate) fn handle_window_event<R: Runtime>(window: &tauri::Window<R>, event: &WindowEvent) {
    if window.label() == "main" {
        if let WindowEvent::CloseRequested { api, .. } = event {
            api.prevent_close();
            let _ = window.hide();
            #[cfg(target_os = "macos")]
            {
                let app = window.app_handle();
                let _ = app.set_activation_policy(tauri::ActivationPolicy::Accessory);
                let _ = app.set_dock_visibility(false);
            }
        }
    }
}
