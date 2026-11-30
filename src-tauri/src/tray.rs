use std::sync::atomic::{AtomicBool, Ordering};
use tauri::menu::{MenuBuilder, MenuItemBuilder};
#[cfg(target_os = "macos")]
use tauri::menu::{PredefinedMenuItem, SubmenuBuilder};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{Emitter, Manager, Runtime, WebviewWindowBuilder, WindowEvent};

use crate::commands::about::AboutOpenRequest;
use crate::commands::settings::SettingsOpenRequest;

static MAIN_WINDOW_CREATING: AtomicBool = AtomicBool::new(false);

fn request_settings_open<R: Runtime>(app: &tauri::AppHandle<R>) {
    if let Some(request) = app.try_state::<SettingsOpenRequest>() {
        request.request();
    }
    let _ = app.emit("settings-requested", ());
    show_main_window(app);
}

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

pub(crate) fn setup<R: Runtime>(app: &mut tauri::App<R>) -> tauri::Result<()> {
    app.manage(SettingsOpenRequest::default());
    app.manage(AboutOpenRequest::default());

    #[cfg(target_os = "macos")]
    {
        let about_item = MenuItemBuilder::with_id("app-about", "About rustuu").build(app)?;
        let settings_item = MenuItemBuilder::with_id("app-settings", "Settings…").build(app)?;
        let separator = PredefinedMenuItem::separator(app)?;
        let quit_item = MenuItemBuilder::with_id("app-quit", "Quit rustuu").build(app)?;
        let application_menu = SubmenuBuilder::new(app, "rustuu")
            .items(&[&about_item, &settings_item, &separator, &quit_item])
            .build()?;
        let menu = MenuBuilder::new(app).item(&application_menu).build()?;
        app.set_menu(menu)?;
        app.on_menu_event(|app, event| match event.id.as_ref() {
            "app-about" => {
                app.state::<AboutOpenRequest>().request();
                let _ = app.emit("about-requested", ());
                show_main_window(app);
            }
            "app-settings" => request_settings_open(app),
            "app-quit" => app.exit(0),
            _ => {}
        });
    }

    let show_item = MenuItemBuilder::with_id("show", "Show Window").build(app)?;
    let settings_item = MenuItemBuilder::with_id("settings", "Settings").build(app)?;
    let quit_item = MenuItemBuilder::with_id("quit", "Quit").build(app)?;
    let menu = MenuBuilder::new(app)
        .items(&[&show_item, &settings_item, &quit_item])
        .build()?;
    let tray = TrayIconBuilder::with_id("main")
        .menu(&menu)
        .show_menu_on_left_click(false)
        .tooltip("rustuu")
        .on_menu_event(|app, event| match event.id.as_ref() {
            "show" => show_main_window(app),
            "settings" => request_settings_open(app),
            "quit" => app.exit(0),
            _ => {}
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                show_main_window(tray.app_handle());
            }
        });
    #[cfg(target_os = "macos")]
    let tray = tray
        .icon(tauri::include_image!("icons/tray-macos.png"))
        .icon_as_template(true);
    #[cfg(target_os = "linux")]
    let tray = tray.icon(tauri::include_image!("icons/tray-linux.png"));
    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    let tray = match app.default_window_icon().cloned() {
        Some(icon) => tray.icon(icon).icon_as_template(true),
        None => tray,
    };

    tray.build(app)?;
    Ok(())
}
